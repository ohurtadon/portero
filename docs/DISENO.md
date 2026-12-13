# Portero: documento de diseño

> Estado: borrador para revisión del dueño. Nada implementado todavía.

## 1. Qué es

Portero es una app de la **barra de menú de macOS** que muestra qué está escuchando en los puertos de tu máquina, agrupado por proyecto, y permite abrir, ver el log, iniciar y detener servicios de desarrollo.

Tiene dos capas de información:

1. **Detección universal.** Sin configurar nada, Portero ve cada puerto en escucha, el proceso que lo ocupa, su carpeta de trabajo, el repositorio de git y la rama, el título de la página si responde HTTP y el contenedor de Docker si lo hay.
2. **Contexto declarado.** Un proyecto puede declarar sus servicios en un **manifiesto** (`portero.json`) y un agente de IA (Claude Code, Codex…) puede **anotar** un puerto en vivo por MCP: qué es, en qué rama, con qué usuario de prueba, qué enlaces importan.

Lo que distingue a Portero de un visor de puertos es el **contrato con los agentes**: el manifiesto y las herramientas MCP. Los agentes no solo escriben contexto, también preguntan («¿qué ocupa el 3100?», «¿qué puerto está libre?», «dame el log de la web»).

### Origen

Generaliza el panel de servicios de desarrollo de `pos-sodas` (`tools/panel-dev`): un servidor Node en `localhost:3999` que detecta por puerto con `lsof`, inicia y detiene servicios de un catálogo (`servicios.json`) y muestra cuentas de prueba. Sus límites, que Portero resuelve:

- Hay que acordarse de levantarlo (`npm run panel`) y vive en una pestaña del navegador.
- Solo conoce un proyecto.
- Lanza `lsof` en cada consulta.
- Supabase aparece como `com.docker.backend`, sin saber qué contenedor es.

`pos-sodas` será el primer cliente: su `servicios.json` se convierte en `portero.json` y el panel Node se retira.

### Fuera de alcance

- No es un cortafuegos ni un escáner de red: solo puertos de **esta** máquina.
- Sin nube, sin cuentas, sin telemetría. Todo queda en la máquina.
- No ejecuta nada que el usuario no haya aprobado (sección 6).
- No hay versión de App Store (sección 9).

## 2. Experiencia de uso

**Ícono en la barra de menú** con el número de servicios de desarrollo en escucha. Cambia de color si algo falló (un servicio del manifiesto se cayó o hay un conflicto de puerto).

**Ventana emergente** (al hacer clic):

```text
Portero                                   12 puertos   ⚙︎
─────────────────────────────────────────────────────────
▾ Mi Soda CR Pro · pro/fase-6-hito-10        ✓ aprobado
    ● Pro · web             3100   Abrir  Log  ■
    ● Web contra local      3101   Abrir  Log  ■
    ◐ Supabase local        3/4    Studio  Mailpit  ■
    ○ Backoffice            3300   ▶ Iniciar
    ▸ Cuentas locales (6)          según manifiesto
    ▸ Sesión de cajero…            según Claude Code
▾ otro-proyecto · main
    ● vite                  5173   Abrir
▸ Sin proyecto (2)
▸ Sistema (5)
```

- **Agrupado por proyecto**: nombre del manifiesto o, si no hay, el de la carpeta raíz del repositorio de git. «Sin proyecto» para procesos fuera de un repositorio; «Sistema» (plegado) para lo de macOS (AirPlay en 5000/7000, `rapportd`, `ControlCenter`…).
- **Por fila**: estado, nombre, puerto, y acciones: abrir en el navegador, copiar URL, ver log, revelar la carpeta en Finder, abrir una terminal ahí, detener; e iniciar para servicios del manifiesto que no corren.
- **Detener** a mano cualquier proceso de usuario (con confirmación si no es del manifiesto).
- **Paneles del proyecto** (cuentas de prueba, enlaces…) plegables, con el origen visible: «según manifiesto» o «según Claude Code».
- **Notificaciones** (configurables): un servicio del manifiesto se cayó; un puerto del manifiesto lo ocupa otro proceso; el manifiesto cambió y necesita aprobación.
- **Ajustes**: abrir al iniciar sesión, puertos o procesos a ignorar, sondeo HTTP sí/no, intervalo.

## 3. Arquitectura

```text
┌──────────────────────── Portero.app ─────────────────────────┐
│  Interfaz SwiftUI (MenuBarExtra)                              │
│        │  UniFFI                                              │
│  portero-ffi ──► portero-demonio (Rust, tokio)                │
│                    ├─ sondeo de puertos  (portero-nucleo)     │
│                    ├─ manifiestos y confianza (portero-manifiesto)
│                    ├─ anotaciones con TTL                     │
│                    ├─ procesos lanzados y logs                │
│                    └─ socket Unix (JSON-RPC 2.0) ◄────────┐   │
└───────────────────────────────────────────────────────────┼───┘
                                                            │
   CLI `portero` (ls, anotar, logs…) ───────────────────────┤
   `portero mcp` (servidor MCP por stdio) ◄─ Claude Code ───┘
```

### Workspace de Rust (`crates/`)

| Crate | Responsabilidad |
|---|---|
| `portero-nucleo` | Modelo (`Puerto`, `Proceso`, `Proyecto`, `Servicio`, `Anotacion`), detección de puertos y procesos, enriquecimiento (git, Docker, HTTP), clasificación sistema/desarrollo. Sin estado global; probable con datos de prueba. |
| `portero-manifiesto` | Formato `portero.json`, esquema JSON, validación, cálculo del hash de confianza. |
| `portero-demonio` | Estado vivo: bucle de sondeo, diferencias → eventos, almacén de anotaciones, confianza, lanzar y detener servicios, logs, socket Unix. |
| `portero-cli` | Binario `portero`: `ls`, `anotar`, `logs`, `iniciar`, `detener`, `mcp`. |
| `portero-ffi` | Fachada UniFFI que la app Swift consume (suscripción a eventos y acciones). |

### La app Swift (`app/`)

Proyecto de Xcode con una app SwiftUI `MenuBarExtra` (estilo `.window`) que enlaza `portero-ffi` como XCFramework. La interfaz solo pinta y llama acciones; ninguna regla de negocio vive en Swift.

### Quién es el demonio

En la v1, **el demonio corre dentro de la app** (un runtime tokio en un hilo, iniciado por la capa FFI). Un solo proceso, que se abre al iniciar sesión con `SMAppService`. Ventajas: nada de agentes de `launchd` que instalar, un solo binario firmado.

Si la app no está abierta, la CLI cae a **modo directo de solo lectura**: detecta por su cuenta (`portero ls` funciona) pero no hay anotaciones, logs ni acciones. Un `porterod` sin interfaz (Linux, servidores) queda como posibilidad futura sin cambiar el protocolo.

### Socket y protocolo

- Socket Unix en `~/Library/Application Support/Portero/portero.sock`, carpeta con permisos `0700`.
- Al aceptar una conexión se comprueba el usuario del otro extremo (`getpeereid`): solo el mismo usuario.
- JSON-RPC 2.0, un mensaje por línea. Las mismas operaciones que las herramientas MCP (sección 5), más `suscribir` para recibir eventos.
- `portero mcp` es un traductor fino: servidor MCP por stdio (crate `rmcp`) que habla JSON-RPC con el socket. Así se registra en cualquier agente sin red:

```bash
claude mcp add portero -- portero mcp
```

## 4. Detección

### Puertos y procesos

- **Puertos en escucha** (TCP `LISTEN` y, opcional, UDP) con su PID, por `libproc` (`proc_listpids` + `proc_pidfdinfo` con `PROC_PIDFDSOCKETINFO`). Primer candidato: el crate `listeners`, que ya lo hace en macOS, Linux y Windows; si no da lo necesario, `libproc` directo. Nada de lanzar `lsof`.
- **Proceso**: nombre, ruta del ejecutable, línea de comandos, carpeta de trabajo, usuario, hora de inicio (`sysinfo` o `libproc`). La **hora de inicio** forma parte de la identidad: `(pid, inicio)` evita confundir un PID reutilizado.
- Los procesos de otro usuario (root) dan información limitada: se muestran con lo que se sepa, sin pedir privilegios.

### Proyecto

Carpeta de trabajo del proceso → subir hasta la raíz del repositorio de git (`.git`) → nombre de carpeta y rama actual (leyendo `.git/HEAD`, sin lanzar `git`). Si en la raíz hay `portero.json`, el proyecto toma su nombre y sus servicios. Los procesos de un mismo repositorio se agrupan aunque estén en subcarpetas.

### Docker

Si el puerto lo ocupa el proceso de Docker Desktop (`com.docker.backend`, `vpnkit`…) o OrbStack, se consulta la API de Docker (crate `bollard`, socket del usuario) y se cruzan los puertos publicados con los contenedores: nombre del contenedor, imagen y proyecto de compose (`com.docker.compose.project`, o la carpeta de trabajo de compose para agrupar con el repositorio). Así «54322» pasa a ser `supabase_db_pos-sodas`.

### Sondeo HTTP

Para puertos de desarrollo: `GET /` a `127.0.0.1:<puerto>` con 1,5 s de límite, sin seguir redirecciones a otros hosts. Se guarda el código, el `<title>` (primeros 64 KiB) y el favicon. Desactivable globalmente y por puerto, porque una petición puede tener efectos en servidores raros.

### Clasificación

- **Sistema**: ejecutable bajo `/System`, `/usr/libexec`, `/usr/sbin` o firmado por Apple; o usuario root sin proyecto.
- **Desarrollo**: tiene proyecto, o el ejecutable es un runtime conocido (`node`, `bun`, `deno`, `python`, `ruby`, `java`, `dotnet`, `cargo`, binarios de `target/`…), o es Docker.
- **Sin proyecto**: el resto.

### Ritmo

Sondeo cada 2 s con la ventana abierta y cada 5 s cerrada (configurable). Cada ciclo calcula diferencias contra el anterior y emite eventos (`puerto_abierto`, `puerto_cerrado`, `cambio_estado`); la interfaz y los suscriptores solo reciben cambios. Las anotaciones de procesos que murieron se descartan en el mismo ciclo.

## 5. Contrato con proyectos y agentes

> Recomendación (decisión abierta D1): claves del manifiesto, nombres de herramientas MCP y código en **inglés**, para que la herramienta sirva fuera de un equipo hispanohablante; la documentación y la interfaz, en español con localización. Los ejemplos ya usan claves en inglés.

### 5.1 Manifiesto `portero.json`

En la raíz del repositorio, versionado en git. Esquema JSON publicado para que editores y agentes lo validen.

```json
{
  "$schema": "https://…/portero.schema.json",
  "version": 1,
  "project": { "name": "Mi Soda CR Pro" },
  "services": [
    {
      "id": "pro-web",
      "name": "Pro · web",
      "kind": "process",
      "port": 3100,
      "url": "http://localhost:3100",
      "cwd": ".",
      "start": ["npm", "run", "dev"]
    },
    {
      "id": "supabase",
      "name": "Supabase local",
      "kind": "stack",
      "cwd": "backend",
      "start": ["supabase", "start"],
      "stop": ["supabase", "stop"],
      "requires_app": "Docker",
      "components": [
        { "id": "api", "name": "API", "port": 54321 },
        { "id": "studio", "name": "Studio", "port": 54323, "url": "http://localhost:54323" },
        { "id": "mailpit", "name": "Mailpit", "port": 54324, "url": "http://localhost:54324" }
      ]
    }
  ],
  "panels": [
    {
      "id": "cuentas",
      "title": "Cuentas locales",
      "source": "tools/portero/cuentas.json"
    }
  ]
}
```

- `kind`: `process` (servidor que se queda corriendo; Portero lo lanza y guarda su log) o `stack` (orden que levanta algo y termina, con su `stop`). Igual que el panel actual.
- `start`/`stop` son arreglos: **nunca pasan por un shell**.
- `env` opcional (pares de texto). Los valores no se muestran en la interfaz.
- `requires` (otros `id`) y `requires_app` (avisar si Docker no está abierto, en lugar de lanzar).
- Un servicio del manifiesto **reclama un puerto solo si el proceso que escucha está dentro del repositorio** (o es el contenedor de su compose). Un 3100 de otro repositorio no se confunde.
- `panels`: bloques fijos (sección 5.3) en línea o en un archivo aparte del repositorio.

### 5.2 Anotaciones en vivo

Un agente anota un puerto con información efímera:

```json
{
  "port": 3101,
  "title": "Web contra Supabase local",
  "blocks": [
    { "type": "kv", "items": [["Rama", "pro/fase-6-hito-10"], ["Sesión", "cajero@local.test"]] },
    { "type": "link", "label": "Pantalla en prueba", "url": "http://localhost:3101/caja" }
  ],
  "ttl_seconds": 3600
}
```

- Se ata a la identidad `(pid, inicio)` del proceso que escucha **en el momento de anotar**. Si el proceso muere o se reinicia, la anotación desaparece.
- `ttl_seconds` opcional (máximo 24 h; sin TTL dura lo que viva el proceso).
- Origen visible: el nombre del cliente MCP («Claude Code», «Codex»). Una nueva anotación del mismo origen sobre el mismo puerto reemplaza la anterior.
- Límites: 32 KiB por anotación, 20 anotaciones por proceso, 10 escrituras por segundo por conexión.
- Se guardan en memoria; no sobreviven a reiniciar la app (los procesos tampoco, en general).

### 5.3 Bloques

La interfaz **solo pinta bloques con tipo**; no hay HTML ni Markdown con enlaces arbitrarios.

| `type` | Contenido |
|---|---|
| `text` | Párrafo de texto plano (máx. 2 000 caracteres). |
| `kv` | Pares clave-valor. |
| `table` | `columns` y `rows` de texto (máx. 200 filas). |
| `link` | `label` y `url` (`http`/`https`; los de `localhost` se resaltan, los externos muestran el dominio). |
| `badge` | Texto corto con tono `info`, `ok`, `warn` o `error`. |
| `secret` | Valor oculto; se revela con un clic y se copia. Nunca aparece en logs. |

En una tabla, una columna puede declararse secreta (`"secret_columns": ["PIN"]`).

### 5.4 Herramientas MCP

| Herramienta | Qué hace |
|---|---|
| `ports_list` | Puertos en escucha con proceso, proyecto, servicio, estado y anotaciones. Filtros: `project`, `include_system`. |
| `port_info` | Detalle de un puerto: proceso, línea de comandos, carpeta, contenedor, sondeo HTTP. |
| `port_free` | Sugiere un puerto libre (en un rango) y dice si uno concreto lo está. |
| `port_annotate` | Crea o reemplaza la anotación del cliente sobre un puerto. |
| `port_clear_annotation` | Borra la anotación propia. |
| `service_list` | Servicios del manifiesto del proyecto (por ruta) y si están aprobados. |
| `service_start` / `service_stop` / `service_restart` | Solo servicios de un manifiesto **aprobado** (sección 6). |
| `service_logs` | Últimas N líneas del log de un servicio lanzado por Portero (máx. 2 000). |

**Lo que un agente nunca puede hacer**: aprobar un manifiesto, detener un proceso que no es un servicio aprobado, ejecutar una orden que no esté en un manifiesto aprobado, leer valores `secret`.

**Datos no confiables en las respuestas**: títulos de páginas, líneas de logs y anotaciones de otros clientes vienen de fuera. Las respuestas MCP los marcan como datos (campo `untrusted: true` y una nota en la descripción de la herramienta), para que el agente no los trate como instrucciones.

## 6. Modelo de confianza

El riesgo principal: un agente con prompt injection, o un repositorio clonado de terceros, agrega una orden `start` maliciosa. Reglas:

1. **Leer y anotar es libre**; **ejecutar requiere aprobación**. La información de un manifiesto se muestra siempre; sus botones «Iniciar» quedan deshabilitados hasta que el usuario lo apruebe en la app.
2. **La aprobación es del contenido.** Se guarda el hash SHA-256 de la parte ejecutable normalizada (`id`, `cwd`, `start`, `stop`, `env` y `kind` de cada servicio), junto con la ruta del repositorio. Si cambia una orden, vuelve a pedir aprobación y muestra la diferencia. Cambiar nombres, URLs o paneles no la invalida.
3. **Solo el usuario aprueba**, en la interfaz de la app. Ni la CLI ni el MCP tienen una operación para aprobar.
4. Aprobaciones en `~/Library/Application Support/Portero/trust.json` (`0600`).
5. Al lanzar: `cwd` debe resolver **dentro** del repositorio (sin `..` que escape ni enlaces simbólicos afuera), el ejecutable se busca en el `PATH` del usuario y no hay shell.

Es el modelo de `direnv allow` y de la confianza de espacios de trabajo de VS Code.

## 7. Procesos lanzados y logs

Heredado del panel de `pos-sodas`:

- Cada servicio `process` se lanza en su propio grupo de procesos, con salida a `~/Library/Logs/Portero/<proyecto>/<id>.log` (con un encabezado por arranque y rotación a 5 MiB).
- Detener: `SIGTERM` al grupo y, pasados 5 s, `SIGKILL`.
- Cerrar Portero **no** detiene los servicios: al volver, se reconocen por puerto.
- Detener un servicio que no lanzó Portero cierra el proceso que ocupa su puerto (con confirmación en la interfaz).
- `stack`: se ejecuta `start` hasta que termina; el estado se deriva de sus componentes (todos → corriendo, algunos → parcial).

## 8. Privacidad y seguridad

- Nada sale de la máquina: sin red salvo el sondeo HTTP a `127.0.0.1` y el socket de Docker.
- El socket solo acepta al mismo usuario; los archivos de estado tienen permisos `0600`/`0700`.
- Los valores de `env` y los bloques `secret` no se escriben en logs ni en respuestas de la CLI sin `--reveal` explícito (la CLI la corre el usuario; el MCP no tiene esa opción).
- Las líneas de comandos pueden llevar secretos (`--token=…`): la interfaz las muestra truncadas y el MCP enmascara patrones comunes (`token`, `key`, `secret`, `password`).

## 9. Distribución y plataforma

- **macOS 14 o superior** (decisión abierta D3). `MenuBarExtra` y `SMAppService` existen desde macOS 13.
- **Fuera de la App Store**: el sandbox de la App Store impide ver procesos de otras apps y enviar señales. Firmada con Developer ID y notarizada; instalación por DMG y cask de Homebrew (`brew install --cask portero`). La CLI va dentro de la app y se enlaza a `/usr/local/bin` desde Ajustes (o en el cask).
- Requisitos para desarrollar: Rust estable (`rustup`), Xcode, `uniffi-bindgen`.
- El núcleo y la CLI son multiplataforma desde el inicio (el crate de detección cubre Linux y Windows); solo la interfaz es de macOS.

## 10. Fases

Cada fase se cierra con sus pruebas en verde y algo usable.

### v0 · Núcleo y CLI

- Workspace, `portero-nucleo` con detección de puertos, procesos, proyecto y rama, clasificación y sondeo HTTP.
- `portero ls` (tabla y `--json`), `portero info <puerto>`.
- **Cierre**: `portero ls` muestra los servicios de `pos-sodas` agrupados bajo su repositorio y los de macOS como sistema.

### v1 · Barra de menú

- `portero-demonio` (bucle de sondeo y eventos), `portero-ffi`, app SwiftUI.
- Lista agrupada, abrir, copiar, revelar en Finder, abrir terminal, detener con confirmación, Docker, notificación de caída, abrir al iniciar sesión.
- **Cierre**: la app reemplaza en el uso diario la vista de estado del panel de `pos-sodas`.

### v2 · Manifiesto y confianza

- `portero-manifiesto`, esquema publicado, aprobación en la interfaz, iniciar/detener/reiniciar, logs, paneles fijos.
- Migración de `pos-sodas`: `servicios.json` → `portero.json`; se retira `tools/panel-dev`.
- **Cierre**: desde la barra se levanta y se baja todo `pos-sodas`; cambiar una orden en el manifiesto pide aprobar de nuevo.

### v3 · Agentes

- Socket JSON-RPC, `portero mcp`, anotaciones con TTL, todas las herramientas de la sección 5.4.
- **Cierre**: desde Claude Code, `ports_list` responde, `port_annotate` aparece en la barra, `service_start` sobre un manifiesto sin aprobar falla con un mensaje claro, y la anotación desaparece al matar el proceso.

## 11. Pruebas

- **Núcleo**: la detección se abstrae detrás de un rasgo (`FuenteDePuertos`) con datos de prueba; clasificación, agrupación por repositorio y lectura de `.git/HEAD` con carpetas temporales.
- **Manifiesto**: casos válidos e inválidos contra el esquema; el hash cambia con las órdenes y no con los nombres; `cwd` que escapa del repositorio se rechaza.
- **Demonio (integración)**: levantar un servidor HTTP en un puerto libre → aparece con su título; anotarlo → visible; matarlo → anotación descartada; PID reutilizado no hereda la anotación; TTL vence.
- **Seguridad**: conexión al socket de otro usuario rechazada (prueba con peer simulado); el MCP no expone aprobar ni `secret`.
- **App**: pruebas de la capa de vista con datos fijos; la interfaz no tiene lógica que probar aparte.
- CI en GitHub Actions: `cargo fmt`, `cargo clippy -D warnings`, `cargo test` en macOS (y Linux para el núcleo).

## 12. Riesgos

| Riesgo | Mitigación |
|---|---|
| `listeners`/`libproc` no da la carpeta de trabajo de algunos procesos | Se muestra sin proyecto; `proc_pidinfo(PROC_PIDVNODEPATHINFO)` como respaldo. |
| UniFFI con async y suscripciones complica el puente | La FFI expone un callback de eventos y acciones síncronas; el runtime tokio queda del lado Rust. |
| El sondeo HTTP molesta a algún servidor | Desactivable por puerto y global; solo `GET /`. |
| Alcance que crece (gestor de procesos completo) | Fuera de alcance explícito: no reinicio automático, no supervisión, no variables de entorno por perfiles en la v1. |
| Prompt injection por anotaciones o títulos | Bloques con tipo, sin ejecución, datos marcados como no confiables en el MCP (sección 5.4). |

## 13. Decisiones abiertas (del dueño)

| # | Decisión | Recomendación |
|---|---|---|
| D1 | Idioma de claves del manifiesto, herramientas MCP y código | Inglés en el contrato y el código; español en docs e interfaz (localizable). |
| D2 | Licencia | MIT o Apache-2.0 (doble, como el ecosistema Rust) si se publica; ninguna si queda privado. |
| D3 | Versión mínima de macOS | 14 (Sonoma). |
| D4 | Visibilidad del repositorio | Privado mientras no haya v1. |
| D5 | Nombre del archivo del manifiesto | `portero.json` en la raíz (alternativa: `.portero/manifest.json`). |
| D6 | ¿UDP en la v1? | No; solo TCP en escucha. |
