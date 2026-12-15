//! Redaction of sensitive values in process argument lists.

use std::ops::Range;

const REDACTED: &str = "[redacted]";

pub(crate) fn mask_arguments(arguments: &[String]) -> Vec<String> {
    classified_arguments(arguments)
        .map(|argument| {
            let mut masked = String::with_capacity(argument.text.len());
            let mut end = 0;
            for range in &argument.ranges {
                masked.push_str(&argument.text[end..range.start]);
                masked.push_str(REDACTED);
                end = range.end;
            }
            masked.push_str(&argument.text[end..]);
            masked
        })
        .collect()
}

pub(crate) fn sensitive_literals(arguments: &[String]) -> impl Iterator<Item = &str> {
    classified_arguments(arguments)
        .flat_map(|argument| {
            let text = argument.text;
            argument
                .whole
                .then_some(text)
                .into_iter()
                .chain(argument.assigned.map(|offset| &text[offset..]))
                .chain(argument.ranges.into_iter().map(move |range| &text[range]))
        })
        .flat_map(|literal| {
            let trimmed = literal.trim();
            [Some(literal), (trimmed != literal).then_some(trimmed)]
                .into_iter()
                .flatten()
        })
        .filter(|literal| !literal.is_empty())
}

/// One argument and the byte ranges of its sensitive values, in order and without overlaps.
struct Classified<'a> {
    text: &'a str,
    /// The whole argument is a sensitive flag's value or a sensitive assignment.
    whole: bool,
    /// Start of the value of a sensitive assignment, even when the whole argument is masked.
    assigned: Option<usize>,
    ranges: Vec<Range<usize>>,
}

fn classified_arguments(arguments: &[String]) -> impl Iterator<Item = Classified<'_>> {
    let mut mask_next = false;
    arguments.iter().map(move |argument| {
        let assignment = argument.find(['=', ':']);
        let name = assignment.map_or(argument.as_str(), |index| &argument[..index]);
        let sensitive = is_sensitive_name(name.trim());

        // Inspect this argument even when it is masked as the preceding flag's value.
        // A preceding flag without a value must not hide a second sensitive flag.
        let separate = mask_next;
        mask_next = sensitive && assignment.is_none() && argument.starts_with('-');

        let assigned = assignment.filter(|_| sensitive).map(|index| index + 1);
        let ranges = if separate {
            std::iter::once(0..argument.len()).collect()
        } else if let Some(offset) = assigned {
            std::iter::once(offset..argument.len()).collect()
        } else {
            url_credentials(argument)
        };
        Classified {
            text: argument,
            whole: separate || assigned.is_some(),
            assigned,
            ranges,
        }
    })
}

/// Finds credentials in URLs such as `postgres://user:password@host`: the password, or the whole
/// user information when it has no password (a token used as the user name).
fn url_credentials(argument: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut search = 0;
    while let Some(found) = argument[search..].find("://") {
        let scheme_end = search + found;
        let start = scheme_end + 3;
        search = start;
        if !argument[..scheme_end]
            .chars()
            .next_back()
            .is_some_and(|character| character.is_ascii_alphanumeric())
        {
            continue;
        }
        let authority_end = argument[start..]
            .find(|character: char| {
                matches!(character, '/' | '?' | '#') || character.is_whitespace()
            })
            .map_or(argument.len(), |index| start + index);
        if let Some(at) = argument[start..authority_end].rfind('@') {
            let at = start + at;
            let secret_start = argument[start..at]
                .find(':')
                .map_or(start, |colon| start + colon + 1);
            if secret_start < at {
                ranges.push(secret_start..at);
            }
        }
        search = authority_end.max(start);
    }
    ranges
}

fn is_sensitive_name(name: &str) -> bool {
    let name = name.strip_prefix("-D").unwrap_or(name);
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return false;
    }
    let components: Vec<_> = name
        .split(['-', '_', '.'])
        .filter(|part| !part.is_empty())
        .collect();
    components
        .iter()
        .any(|part| has_sensitive_word(part) || has_sensitive_suffix(part))
        // `PWD` alone is the working directory; `MYSQL_PWD` or `--db-pwd` is a password.
        || (components.len() > 1 && components.iter().any(|part| part.eq_ignore_ascii_case("pwd")))
}

fn has_sensitive_word(component: &str) -> bool {
    const NAMES: &[&[u8]] = &[
        b"token",
        b"key",
        b"secret",
        b"password",
        b"passwd",
        b"apikey",
        b"credential",
        b"credentials",
        b"auth",
        b"authorization",
        b"cookie",
        b"dsn",
    ];
    let bytes = component.as_bytes();
    (0..bytes.len())
        .filter(|&start| is_word_boundary(bytes, start))
        .any(|start| {
            NAMES.iter().any(|name| {
                let end = start + name.len();
                bytes.get(start..end).is_some_and(|word| {
                    word.eq_ignore_ascii_case(name) && is_word_boundary(bytes, end)
                })
            })
        })
}

/// Names written as one word, such as `PGPASSWORD` or `ghtoken`, end with the sensitive word.
fn has_sensitive_suffix(component: &str) -> bool {
    const SUFFIXES: &[&str] = &["password", "passwd", "secret", "token"];
    let lower = component.to_ascii_lowercase();
    SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
}

fn is_word_boundary(bytes: &[u8], index: usize) -> bool {
    // Recognize camel case around a sensitive name without splitting the name itself.
    index == 0
        || index == bytes.len()
        || (bytes[index].is_ascii_uppercase()
            && (bytes[index - 1].is_ascii_lowercase()
                || bytes[index - 1].is_ascii_digit()
                || bytes.get(index + 1).is_some_and(u8::is_ascii_lowercase)))
}

#[cfg(test)]
mod tests {
    use crate::CommandLine;

    fn command(arguments: &[&str]) -> CommandLine {
        arguments
            .iter()
            .copied()
            .map(String::from)
            .collect::<Vec<_>>()
            .into()
    }

    #[test]
    fn masks_values_of_named_assignments() {
        let raw = [
            "my-app",
            "--token=example-token",
            "--api-key=example-key==",
            "CLIENT_SECRET=example secret",
            "-Ddb.password=example-password",
            "X-Api-Key: example-header",
        ];
        let command = command(&raw);
        assert_eq!(
            command.masked_arguments(),
            [
                "my-app",
                "--token=[redacted]",
                "--api-key=[redacted]",
                "CLIENT_SECRET=[redacted]",
                "-Ddb.password=[redacted]",
                "X-Api-Key:[redacted]",
            ]
        );
        assert_eq!(command.as_slice(), raw);
    }

    #[test]
    fn masks_the_separate_values_of_sensitive_flags() {
        let command = command(&[
            "my-app",
            "--TOKEN",
            "example-token",
            "--APIKey",
            "example-key",
            "--clientSecret",
            "with spaces",
            "-Password",
            "-starts-with-a-dash",
            "--port",
            "3000",
        ]);
        assert_eq!(
            command.masked_arguments(),
            [
                "my-app",
                "--TOKEN",
                "[redacted]",
                "--APIKey",
                "[redacted]",
                "--clientSecret",
                "[redacted]",
                "-Password",
                "[redacted]",
                "--port",
                "3000"
            ]
        );
    }

    #[test]
    fn finds_literals_for_redacting_process_output() {
        let command = command(&[
            "my-app",
            "X-Api-Key: fixture-header=",
            "--token",
            "fixture-token:rest",
            "--secret",
            "--password=fixture-password",
            "--label=fixture-public",
        ]);
        let values: Vec<_> = command.sensitive_argument_literals().collect();
        for secret in ["fixture-header=", "fixture-token:rest", "fixture-password"] {
            assert!(values.contains(&secret));
        }
        assert!(!values.contains(&"fixture-public"));
    }

    #[test]
    fn masks_sensitive_flags_even_after_another_flag_without_a_value() {
        let command = command(&[
            "my-app",
            "--token",
            "--password",
            "example-password",
            "--secret",
        ]);
        assert_eq!(
            command.masked_arguments(),
            ["my-app", "--token", "[redacted]", "[redacted]", "--secret"]
        );
    }

    #[test]
    fn masks_mixed_case_names_without_splitting_them() {
        let command = command(&[
            "--APIkey=example-key",
            "--passWord=example-password",
            "--toKen",
            "example-token",
            "--clientSeCret=example-secret",
        ]);
        assert_eq!(
            command.masked_arguments(),
            [
                "--APIkey=[redacted]",
                "--passWord=[redacted]",
                "--toKen",
                "[redacted]",
                "--clientSeCret=[redacted]",
            ]
        );
    }

    #[test]
    fn handles_repeated_flags_and_empty_assigned_values() {
        let command = command(&[
            "--apikey=",
            "--token",
            "",
            "--token",
            "example-token",
            "--token=example-token",
        ]);
        assert_eq!(
            command.masked_arguments(),
            [
                "--apikey=[redacted]",
                "--token",
                "[redacted]",
                "--token",
                "[redacted]",
                "--token=[redacted]",
            ]
        );
    }

    #[test]
    fn preserves_unrelated_arguments_even_when_they_contain_similar_words() {
        let raw = [
            "my-app",
            "--keyboard",
            "ansi",
            "--monkey=capuchin",
            "--tokenizer=bpe",
            "--ordinary=my-password-manager",
            "--label=two words",
            "https://example.test/app?mode=local",
            "/tmp/app-secret.log",
            "--title=secrét",
            "",
            "--",
        ];
        assert_eq!(command(&raw).masked_arguments(), raw);
    }

    #[test]
    fn leaves_an_empty_command_line_empty() {
        assert_eq!(
            CommandLine::default().masked_arguments(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn masks_one_word_names_extra_names_and_url_credentials() {
        let command = command(&[
            "my-app",
            "PGPASSWORD=example-password",
            "MYSQL_PWD=example-password",
            "PWD=/Users/example/project",
            "Authorization: Bearer example-token",
            "--auth",
            "example-auth",
            "--credentials=example-credentials",
            "SENTRY_DSN=https://example-key@sentry.example.test/1",
            "postgres://app:example-password@localhost:5432/db",
            "DATABASE_URL=mysql://root:example-password@127.0.0.1/app",
            "--remote=https://example-token@git.example.test/org/repo.git",
            "--author=Example Person",
            "--oauth-client-id=public-id",
            "https://example.test/path@not-userinfo",
        ]);
        assert_eq!(
            command.masked_arguments(),
            [
                "my-app",
                "PGPASSWORD=[redacted]",
                "MYSQL_PWD=[redacted]",
                "PWD=/Users/example/project",
                "Authorization:[redacted]",
                "--auth",
                "[redacted]",
                "--credentials=[redacted]",
                "SENTRY_DSN=[redacted]",
                "postgres://app:[redacted]@localhost:5432/db",
                "DATABASE_URL=mysql://root:[redacted]@127.0.0.1/app",
                "--remote=https://[redacted]@git.example.test/org/repo.git",
                "--author=Example Person",
                "--oauth-client-id=public-id",
                "https://example.test/path@not-userinfo",
            ]
        );
        let literals: Vec<_> = command.sensitive_argument_literals().collect();
        for secret in ["example-password", "example-token", "example-auth"] {
            assert!(literals.contains(&secret), "{secret}");
        }
        assert!(!literals.contains(&"public-id"));
    }
}
