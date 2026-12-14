//! Redaction of sensitive values in process argument lists.

const REDACTED: &str = "[redacted]";

pub(crate) fn mask_arguments(arguments: &[String]) -> Vec<String> {
    classified_arguments(arguments)
        .map(|(argument, separate, assignment)| {
            if separate {
                REDACTED.into()
            } else if let Some(offset) = assignment {
                format!("{}{REDACTED}", &argument[..offset])
            } else {
                argument.into()
            }
        })
        .collect()
}

pub(crate) fn sensitive_literals(arguments: &[String]) -> impl Iterator<Item = &str> {
    classified_arguments(arguments)
        .flat_map(|(argument, separate, assignment)| {
            [
                (separate || assignment.is_some()).then_some(argument),
                assignment.map(|offset| &argument[offset..]),
            ]
            .into_iter()
            .flatten()
        })
        .flat_map(|literal| {
            let trimmed = literal.trim();
            [Some(literal), (trimmed != literal).then_some(trimmed)]
                .into_iter()
                .flatten()
        })
        .filter(|literal| !literal.is_empty())
}

fn classified_arguments(arguments: &[String]) -> impl Iterator<Item = (&str, bool, Option<usize>)> {
    let mut mask_next = false;
    arguments.iter().map(move |argument| {
        let assignment = argument.find(['=', ':']);
        let name = assignment.map_or(argument.as_str(), |index| &argument[..index]);
        let sensitive = is_sensitive_name(name.trim());

        // Inspect this argument even when it is masked as the preceding flag's value.
        // A preceding flag without a value must not hide a second sensitive flag.
        let separate = mask_next;
        mask_next = sensitive && assignment.is_none() && argument.starts_with('-');

        (
            argument.as_str(),
            separate,
            assignment.filter(|_| sensitive).map(|index| index + 1),
        )
    })
}

fn is_sensitive_name(name: &str) -> bool {
    let name = name.strip_prefix("-D").unwrap_or(name);
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return false;
    }
    name.split(['-', '_', '.']).any(has_sensitive_word)
}

fn has_sensitive_word(component: &str) -> bool {
    const NAMES: &[&[u8]] = &[b"token", b"key", b"secret", b"password", b"apikey"];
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
}
