use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[path = "codex_pane_interpreter.rs"]
mod codex_pane_interpreter;
#[path = "daemon_readiness.rs"]
mod daemon_readiness;

/// Fixture roots live under `/var/tmp` so the AF_UNIX socket stays inside
/// `SUN_LEN`. The macOS default temp dir is long enough to make every daemon
/// start fail with `path must be shorter than SUN_LEN` before any product
/// behavior is reachable. Unlike `/tmp`, `/var/tmp` does not inherit a host
/// `.agent-collab` marker that changes public context root resolution.
const FIXTURE_ROOT_PREFIX: &str = "/var/tmp/v23f";

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
pub static TMUX_FIXTURE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub const ROUTES_FILE: &str = "routes.json";
pub const HOST_LOG: &str = "log.txt";

pub fn assert_consumed_message_lookup(output: &Output, message_id: &str) {
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("MESSAGE_CONSUMED"),
        "recv must consume {message_id}: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn pane_cli_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/pane_cli.py")
}

pub fn collab_test_binary() -> PathBuf {
    std::env::var_os("COLLAB_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_collab")))
}

pub fn collab_test_mcp_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("COLLAB_TEST_MCP_BINARY") {
        return PathBuf::from(path);
    }
    let cli = std::env::var_os("COLLAB_TEST_BINARY").map(PathBuf::from);
    if let Some(cli) = cli {
        return cli
            .parent()
            .expect("COLLAB_TEST_BINARY has a parent")
            .join("collab-mcp");
    }
    PathBuf::from(env!("CARGO_BIN_EXE_collab-mcp"))
}

pub fn unique_root(label: &str) -> PathBuf {
    PathBuf::from(format!(
        "{FIXTURE_ROOT_PREFIX}-{label}-{}-{}",
        std::process::id(),
        FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ))
}

pub fn seed_baseline(root: &Path) {
    std::fs::create_dir_all(root.join(".agent-collab")).expect("seed project baseline");
}

#[derive(Clone)]
pub struct Pane {
    pub server_pid: u32,
    pub pane_id: String,
    pub session_anchor: String,
    pub thread_anchor: String,
}

pub struct Fixture {
    pub binary: PathBuf,
    pub root: PathBuf,
    pub host_state: PathBuf,
    pub tmux_socket: PathBuf,
    daemon: Option<Child>,
    owned_sessions: std::sync::Mutex<Vec<String>>,
}

/// Owns a public consumer command running in the fixture's selected pane.
///
/// The pane process receives the challenge through its own tty, exactly like
/// an interactive participant. The fixture only supplies the command to run;
/// it never writes the challenge into the process environment.
pub struct PaneConsumer {
    pub stdout: PathBuf,
    pub stderr: PathBuf,
}

impl PaneConsumer {
    pub fn output(&self) -> String {
        format!(
            "{}{}",
            std::fs::read_to_string(&self.stdout).unwrap_or_default(),
            std::fs::read_to_string(&self.stderr).unwrap_or_default()
        )
    }
}

impl Fixture {
    pub fn isolated(label: &str) -> (Self, Pane) {
        Self::isolated_with_pane_command(label, "sleep 600")
    }

    pub fn isolated_with_pane_command(label: &str, pane_command: &str) -> (Self, Pane) {
        let root = unique_root(label);
        let host_state = root.join("h");
        let tmux_socket = root.join("t.sock");
        std::fs::create_dir_all(&host_state).expect("create isolated host state");
        seed_baseline(&root);
        let mut fixture = Self {
            binary: collab_test_binary(),
            root,
            host_state,
            tmux_socket: tmux_socket.clone(),
            daemon: None,
            owned_sessions: std::sync::Mutex::new(Vec::new()),
        };
        tmux(
            &tmux_socket,
            &["new-session", "-d", "-s", label, pane_command],
        );
        fixture.track_tmux_session(label);
        std::fs::write(
            fixture.host_state.join("tmux-endpoints.json"),
            serde_json::to_vec(&json!({"endpoints": [tmux_socket]})).unwrap(),
        )
        .unwrap();
        let server_pid =
            String::from_utf8(tmux(&tmux_socket, &["display-message", "-p", "#{pid}"]).stdout)
                .expect("tmux server pid is utf8")
                .trim()
                .parse::<u32>()
                .expect("tmux server pid is numeric");
        let pane_id =
            String::from_utf8(tmux(&tmux_socket, &["display-message", "-p", "#{pane_id}"]).stdout)
                .expect("pane id is utf8")
                .trim()
                .to_owned();
        fixture.start_pane_runner_on_socket(&tmux_socket, &pane_id, pane_command);
        fixture.start_daemon();
        let pane = Pane {
            server_pid,
            pane_id: pane_id.clone(),
            session_anchor: format!("session-{pane_id}"),
            thread_anchor: format!("thread-{pane_id}"),
        };
        (fixture, pane)
    }

    pub fn run_in_pane(&self, pane: &Pane, label: &str, script: &str) -> PaneConsumer {
        self.run_script_in_pane_on_socket(&self.tmux_socket, pane, label, script)
    }

    /// A participant that reads a challenge must own the private pane's tty.
    pub fn run_interactive_in_pane(&self, pane: &Pane, label: &str, script: &str) -> PaneConsumer {
        let stdout = self.root.join(format!("{label}.stdout"));
        let stderr = self.root.join(format!("{label}.stderr"));
        let script_path = self.root.join(format!("{label}.sh"));
        let mut launch = String::from("unset COLLAB_APPSERVER_SOCKET CODEX_APP_SERVER_SOCKET COLLAB_APPSERVER_NAMESPACE DSH_SESSION_ID\n");
        for (key, value) in [
            ("COLLAB_BINARY", self.binary.to_string_lossy().into_owned()),
            ("PROJECT_ROOT", self.root.to_string_lossy().into_owned()),
            (
                "COLLAB_STATE_DIR",
                self.host_state.to_string_lossy().into_owned(),
            ),
            (
                "HOME",
                self.root.join("home").to_string_lossy().into_owned(),
            ),
            (
                "CODEX_HOME",
                self.root.join("home").to_string_lossy().into_owned(),
            ),
            ("CODEX_SESSION_ID", pane.session_anchor.clone()),
            ("CODEX_THREAD_ID", pane.thread_anchor.clone()),
            ("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex TUI".into()),
            ("PANE_STDOUT", stdout.to_string_lossy().into_owned()),
            ("PANE_STDERR", stderr.to_string_lossy().into_owned()),
        ] {
            launch.push_str(&format!("export {key}={}\n", shell_quote(&value)));
        }
        launch.push_str(&format!(
            "cd {}\n",
            shell_quote(&self.root.to_string_lossy())
        ));
        launch.push_str(script);
        std::fs::write(&script_path, launch).unwrap();
        let command = format!("exec sh {}", shell_quote(&script_path.to_string_lossy()));
        tmux(
            &self.tmux_socket,
            &["respawn-pane", "-k", "-t", &pane.pane_id, &command],
        );
        PaneConsumer { stdout, stderr }
    }

    pub fn run_script_in_pane_on_socket(
        &self,
        socket: &Path,
        pane: &Pane,
        label: &str,
        script: &str,
    ) -> PaneConsumer {
        self.ensure_pane_runner_on_socket(socket, &pane.pane_id);
        let stdout = self.root.join(format!("{label}.stdout"));
        let stderr = self.root.join(format!("{label}.stderr"));
        let script_path = self.root.join(format!("{label}.sh"));
        std::fs::write(&script_path, script).expect("write selected-pane consumer");
        let mut command = self.pane_cli_script_command("script", socket, pane);
        command
            .arg("--script")
            .arg(&script_path)
            .env("COLLAB_BINARY", &self.binary)
            .env("PROJECT_ROOT", &self.root)
            .env("COLLAB_STATE_DIR", &self.host_state)
            .env("HOME", self.root.join("home"))
            .env("CODEX_HOME", self.root.join("home"))
            .env("CODEX_SESSION_ID", &pane.session_anchor)
            .env("CODEX_THREAD_ID", &pane.thread_anchor)
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex TUI")
            .env("PANE_STDOUT", &stdout)
            .env("PANE_STDERR", &stderr);
        let output = command.output().expect("send private pane script request");
        assert!(
            output.status.success(),
            "private pane script request failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        PaneConsumer { stdout, stderr }
    }

    pub fn start_pane_runner_on_socket(&self, socket: &Path, pane_id: &str, initial_command: &str) {
        self.start_pane_runner_with_interpreter(socket, pane_id, initial_command, "python3");
    }

    pub fn start_codex_pane_runner(&self, pane: &Pane) {
        let interpreter = format!("exec {}", codex_pane_interpreter::command(&self.root));
        self.start_pane_runner_with_interpreter(&self.tmux_socket, &pane.pane_id, "", &interpreter);
    }

    pub fn show_codex_idle_prompt(&self, pane: &Pane) {
        // The pane observation must see program output. Echo of injected
        // input depends on the platform's tty settings.
        let output = self.run_in_pane(
            pane,
            "codex-idle-prompt",
            "printf '\\r\\n%s\\r\\n' '> fixture idle' > /dev/tty && printf 'rendered\\n'",
        );
        let capture = || {
            String::from_utf8_lossy(
                &tmux(
                    &self.tmux_socket,
                    &["capture-pane", "-p", "-t", &pane.pane_id],
                )
                .stdout,
            )
            .into_owned()
        };
        assert!(
            wait_until(Duration::from_secs(3), || {
                capture()
                    .lines()
                    .any(|line| line.starts_with("> fixture idle"))
            }),
            "Codex fixture did not render an idle prompt: stdout={:?}, stderr={:?}, pane={}",
            std::fs::read_to_string(output.stdout),
            std::fs::read_to_string(output.stderr),
            capture()
        );
    }

    fn start_pane_runner_with_interpreter(
        &self,
        socket: &Path,
        pane_id: &str,
        initial_command: &str,
        interpreter: &str,
    ) {
        let ready = self.root.join(format!(
            "pane-runner-{}.ready",
            pane_id.trim_start_matches('%')
        ));
        std::fs::remove_file(&ready).ok();
        let command = format!(
            "{interpreter} {} runner --socket {} --pane-id {} --root {} --initial-command {}",
            shell_quote(&pane_cli_script().to_string_lossy()),
            shell_quote(&socket.to_string_lossy()),
            shell_quote(pane_id),
            shell_quote(&self.root.to_string_lossy()),
            shell_quote(initial_command),
        );
        tmux(socket, &["respawn-pane", "-k", "-t", pane_id, &command]);
        assert!(
            wait_until(Duration::from_secs(10), || {
                self.pane_runner_is_current(socket, pane_id)
            }),
            "private pane runner did not become ready for {pane_id}"
        );
    }

    fn pane_runner_is_current(&self, socket: &Path, pane_id: &str) -> bool {
        let ready = self.root.join(format!(
            "pane-runner-{}.ready",
            pane_id.trim_start_matches('%')
        ));
        let recorded = std::fs::read_to_string(ready).unwrap_or_default();
        let output = Command::new("tmux")
            .arg("-S")
            .arg(socket)
            .args(["display-message", "-p", "-t", pane_id, "#{pane_pid}"])
            .output();
        output.is_ok_and(|output| {
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).trim() == recorded.trim()
        })
    }

    fn ensure_pane_runner_on_socket(&self, socket: &Path, pane_id: &str) {
        if !self.pane_runner_is_current(socket, pane_id) {
            self.start_pane_runner_on_socket(socket, pane_id, "sleep 600");
        }
    }

    pub fn declare_tmux_endpoint(&self, socket: &Path) {
        let path = self.host_state.join("tmux-endpoints.json");
        let mut declaration: Value = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_else(|| json!({"endpoints": []}));
        let endpoint = socket.to_string_lossy().into_owned();
        let endpoints = declaration["endpoints"]
            .as_array_mut()
            .expect("tmux endpoint declaration");
        if !endpoints
            .iter()
            .any(|value| value.as_str() == Some(endpoint.as_str()))
        {
            endpoints.push(Value::String(endpoint));
        }
        std::fs::write(&path, serde_json::to_vec(&declaration).unwrap())
            .expect("declare private tmux endpoint");
    }

    pub fn without_tmux(label: &str) -> Self {
        let root = unique_root(label);
        let host_state = root.join("h");
        std::fs::create_dir_all(&host_state).expect("create isolated host state");
        seed_baseline(&root);
        let mut fixture = Self {
            binary: collab_test_binary(),
            root: root.clone(),
            host_state,
            tmux_socket: root.join("unused.sock"),
            daemon: None,
            owned_sessions: std::sync::Mutex::new(Vec::new()),
        };
        fixture.start_daemon();
        fixture
    }

    pub fn configured_command(&self, args: &[&str], pane: Option<&Pane>) -> Command {
        if let Some(pane) = pane {
            return self.command_on_socket(&self.tmux_socket, args, pane);
        }
        let mut command = Command::new(&self.binary);
        command
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .env(
                "PATH",
                std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into()),
            )
            .env("LC_ALL", "en_US.UTF-8")
            .env("HOME", self.root.join("home"))
            .env("CODEX_HOME", self.root.join("home"))
            .env("COLLAB_STATE_DIR", &self.host_state)
            .env("COLLAB_TEST_ITERM2_ATTACHMENT", "fixture")
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex TUI")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID");
        for (key, value) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("COLLAB_TEST_") {
                command.env(key, value);
            }
        }
        command
    }

    /// Install the repository Rex CLI fixture at the public binary's isolated
    /// HOME location. The wrapper supplies the fixture control environment that
    /// the production adapter intentionally strips from `REX_*` variables.
    pub fn install_rex_fixture_cli(&self) -> PathBuf {
        let script = self.root.join("rex-cli-fixture.py");
        std::fs::write(
            &script,
            include_str!("../../src/operators/adapters/rex/fixture_rex.py"),
        )
        .expect("write Rex CLI fixture");
        let installed = self.root.join(
            "home/Applications/Rex Beta.app/Contents/Helpers/Rex Server.rex/Contents/MacOS/rex",
        );
        std::fs::create_dir_all(installed.parent().expect("Rex CLI parent"))
            .expect("create isolated Rex CLI directory");
        std::fs::write(
            &installed,
            format!(
                "#!/bin/sh\nexport REXPRIMITIVE_LOG_DIR={}\nexport REXPRIMITIVE_SCENARIO_FILE={}\nexport REXPRIMITIVE_BARRIER_DIR={}\nexec python3 {} \"$@\"\n",
                shell_quote(&self.root.to_string_lossy()),
                shell_quote(&self.root.join("rex-scenario").to_string_lossy()),
                shell_quote(&self.root.to_string_lossy()),
                shell_quote(&script.to_string_lossy()),
            ),
        )
        .expect("write Rex CLI wrapper");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o700))
            .expect("make Rex CLI wrapper executable");
        installed
    }

    pub fn command_on_socket(&self, socket: &Path, args: &[&str], pane: &Pane) -> Command {
        self.ensure_pane_runner_on_socket(socket, &pane.pane_id);
        let mut command = self.pane_cli_script_command("client", socket, pane);
        command
            .arg("--")
            .args(args)
            .env("HOME", self.root.join("home"))
            .env("CODEX_HOME", self.root.join("home"))
            .env("CODEX_SESSION_ID", &pane.session_anchor)
            .env("CODEX_THREAD_ID", &pane.thread_anchor)
            .env_remove("CODEX_APP_TOOLS_PIPE_PATH")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID");
        command
    }

    pub fn ensure_agent_binaries(&self) -> (PathBuf, PathBuf) {
        let bin_dir = self.root.join("agent_bin");
        std::fs::create_dir_all(&bin_dir).expect("create agent_bin directory");
        let agy = bin_dir.join("agy");
        let codex = bin_dir.join("codex");
        #[cfg(unix)]
        {
            if !agy.exists() {
                let _ = std::os::unix::fs::symlink("/bin/sh", &agy);
            }
            if !codex.exists() {
                let _ = std::os::unix::fs::symlink("/bin/sh", &codex);
            }
        }
        (agy, codex)
    }

    pub fn agy_command_on_socket(&self, args: &[&str], pane: &Pane) -> Command {
        let (agy, _) = self.ensure_agent_binaries();
        self.ensure_pane_runner_on_socket(&self.tmux_socket, &pane.pane_id);
        let mut command =
            self.pane_cli_script_command_with_binary("client", &self.tmux_socket, pane, &agy);
        command
            .arg("--")
            .args([
                "-c",
                "\"$@\"; s=$?; exit $s",
                "_",
                self.binary.to_str().expect("binary path"),
            ])
            .args(args)
            .env("HOME", self.root.join("home"))
            .env("CODEX_HOME", self.root.join("home"))
            .env("CODEX_SESSION_ID", &pane.session_anchor)
            .env("CODEX_THREAD_ID", &pane.thread_anchor)
            .env_remove("CODEX_APP_TOOLS_PIPE_PATH")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID");
        command
    }

    pub fn nested_codex_command_on_socket(&self, args: &[&str], pane: &Pane) -> Command {
        let (agy, codex) = self.ensure_agent_binaries();
        self.ensure_pane_runner_on_socket(&self.tmux_socket, &pane.pane_id);
        let mut command =
            self.pane_cli_script_command_with_binary("client", &self.tmux_socket, pane, &agy);
        command
            .arg("--")
            .arg("-c")
            .arg("\"$0\" -c '\"$@\"; s=$?; exit $s' _ \"$@\"; s=$?; exit $s")
            .arg(&codex)
            .arg(self.binary.to_str().expect("binary path"))
            .args(args)
            .env("HOME", self.root.join("home"))
            .env("CODEX_HOME", self.root.join("home"))
            .env("CODEX_SESSION_ID", &pane.session_anchor)
            .env("CODEX_THREAD_ID", &pane.thread_anchor)
            .env_remove("CODEX_APP_TOOLS_PIPE_PATH")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID");
        command
    }

    fn pane_cli_script_command(&self, mode: &str, socket: &Path, pane: &Pane) -> Command {
        self.pane_cli_script_command_with_binary(mode, socket, pane, &self.binary)
    }

    fn pane_cli_script_command_with_binary(
        &self,
        mode: &str,
        socket: &Path,
        pane: &Pane,
        binary: &Path,
    ) -> Command {
        let mut command = Command::new("python3");
        command
            .arg(pane_cli_script())
            .arg(mode)
            .arg("--socket")
            .arg(socket)
            .arg("--pane-id")
            .arg(&pane.pane_id)
            .arg("--root")
            .arg(&self.root)
            .arg("--binary")
            .arg(binary)
            .current_dir(&self.root)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env(
                "PANE_CONTROL_PATH",
                std::env::var_os("PATH").unwrap_or_default(),
            )
            .env("COLLAB_STATE_DIR", &self.host_state)
            .env("COLLAB_TEST_ITERM2_ATTACHMENT", "fixture")
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex TUI")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID");
        command
    }

    fn start_daemon(&mut self) {
        let command = self.configured_command(&["serve"], None);
        self.start_daemon_with(command);
    }

    fn start_daemon_with(&mut self, mut command: Command) {
        assert!(self.daemon.is_none(), "fixture daemon already owned");
        let log_path = self.root.join("test-daemon.log");
        let log = std::fs::File::create(&log_path).expect("create fixture daemon log");
        self.daemon = Some(
            command
                .stdin(Stdio::null())
                .stdout(log.try_clone().expect("clone fixture daemon log"))
                .stderr(log)
                .spawn()
                .expect("spawn isolated collab serve"),
        );
        let socket = self.host_state.join("server.sock");
        // The daemon answers Ping in well under a second once scheduled, but a
        // parallel test run can starve that long: the readiness wait shares the
        // machine with every other lane's daemons and MCP children. Wait like
        // the other fixtures do, instead of mistaking contention for a hang.
        daemon_readiness::wait_for_ping(
            self.daemon.as_mut().unwrap(),
            &socket,
            Duration::from_secs(30),
        );
    }

    fn reap_daemon(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
            }
            let _ = child.wait();
        }
    }

    pub fn command(&self, args: &[&str], pane: Option<&Pane>) -> Output {
        self.configured_command(args, pane)
            .output()
            .expect("run public collab CLI")
    }

    pub fn spawn_command(&self, args: &[&str], pane: Option<&Pane>) -> Child {
        self.configured_command(args, pane)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn public collab CLI")
    }

    pub fn command_status(&self, args: &[&str], pane: Option<&Pane>) -> i32 {
        self.command(args, pane).status.code().unwrap_or(-1)
    }

    pub fn run_ok(&self, args: &[&str], pane: Option<&Pane>) -> Value {
        let output = self.command(args, pane);
        assert!(
            output.status.success(),
            "collab {args:?} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("collab CLI emits JSON")
    }

    pub fn context(&self, operation_id: Option<&str>, pane: Option<&Pane>) -> Value {
        let mut args = vec!["context"];
        if let Some(operation_id) = operation_id {
            args.extend(["--op", operation_id]);
        }
        self.run_ok(&args, pane)
    }

    /// Seed through one public context invocation before testing recovery.
    pub fn registered_context(&self, operation_id: &str, pane: &Pane) -> Value {
        self.registered_participant(Some(operation_id), operation_id, pane)
    }

    /// Exercise automatic operation-id creation with a genuine participant.
    pub fn registered_automatic_context(&self, pane: &Pane) -> Value {
        self.registered_participant(None, "automatic-registration", pane)
    }

    fn registered_participant(
        &self,
        operation_id: Option<&str>,
        label: &str,
        pane: &Pane,
    ) -> Value {
        let done = self.root.join(format!("{label}.participant-done"));
        let result = self.root.join(format!("{label}.participant-result"));
        let invocation = operation_id
            .map(|id| format!("--op {}", shell_quote(id)))
            .unwrap_or_default();
        let script =
            format!(
            "\"$COLLAB_BINARY\" context {} >{} 2>\"$PANE_STDERR\"\nprintf done >{}\nsleep 600\n",
            invocation, shell_quote(&result.to_string_lossy()), shell_quote(&done.to_string_lossy())
        );
        let consumer = self.run_in_pane(pane, label, &script);
        assert!(
            wait_until(Duration::from_secs(15), || done.exists()),
            "participant setup did not complete: {} {}",
            consumer.output(),
            std::fs::read_to_string(&result).unwrap_or_default()
        );
        let result: Value = serde_json::from_slice(&std::fs::read(result).unwrap()).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["result"]["outcome"], "completed", "{result}");
        if operation_id.is_none() {
            let initial = &result;
            let emitted_id = initial["operation_id"]
                .as_str()
                .expect("automatic public context emitted operation id");
            return self.registered_participant(Some(emitted_id), "automatic-readback", pane);
        }
        result
    }

    pub fn context_query(&self, operation_id: &str, pane: Option<&Pane>) -> Value {
        self.run_ok(&["context", "--op", operation_id, "--query"], pane)
    }

    pub fn context_provide(
        &self,
        operation_id: &str,
        provide: &Value,
        pane: Option<&Pane>,
    ) -> Value {
        let provide = serde_json::to_string(provide).expect("serialize provide facts");
        self.run_ok(
            &["context", "--op", operation_id, "--provide", &provide],
            pane,
        )
    }

    pub fn context_save(&self, operation_id: &str, provide: &Value, pane: Option<&Pane>) -> Value {
        let provide = serde_json::to_string(provide).expect("serialize provide facts");
        self.run_ok(
            &[
                "context",
                "--op",
                operation_id,
                "--provide",
                &provide,
                "--save",
            ],
            pane,
        )
    }

    pub fn project_state(&self) -> PathBuf {
        self.project_state_for(&self.root, "appserver-cli")
    }

    pub fn project_state_for(&self, project: &Path, app_scope: &str) -> PathBuf {
        let root = std::fs::canonicalize(project).unwrap();
        let routes: Vec<Value> =
            serde_json::from_slice(&std::fs::read(self.host_routes()).unwrap()).unwrap();
        let matches: Vec<_> = routes
            .iter()
            .filter(|route| {
                route["project_scope"] == root.to_string_lossy().as_ref()
                    && route["app_scope_id"] == app_scope
            })
            .collect();
        assert_eq!(matches.len(), 1, "one exact current project/app route");
        PathBuf::from(matches[0]["storage_root"].as_str().unwrap())
            .join(".agent-collab/server/state.json")
    }

    pub fn current_state(&self) -> Value {
        serde_json::from_slice::<Value>(&std::fs::read(self.project_state()).unwrap()).unwrap()
            ["state"]
            .clone()
    }

    pub fn current_state_for(&self, project: &Path, app_scope: &str) -> Value {
        serde_json::from_slice::<Value>(
            &std::fs::read(self.project_state_for(project, app_scope)).unwrap(),
        )
        .unwrap()["state"]
            .clone()
    }

    /// Compare current control/business resources, including explicit absence.
    /// Live monitor observations have an independent writer and are excluded;
    /// identity, ownership, tasks, messages and actual receipts remain complete.
    pub fn current_resources(&self) -> Value {
        fn read(path: &Path) -> Value {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                    if path.file_name().unwrap() == "state.json" {
                        let state = value["state"].as_object_mut().unwrap();
                        state.remove("agent_activity");
                        state.remove("agent_presence");
                        state.remove("revision");
                        state.remove("sequence");
                        let global = state.get_mut("global").unwrap().as_object_mut().unwrap();
                        global.remove("revision");
                        global.remove("sequence");
                    }
                    value
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
                Err(error) => panic!("read current resource {}: {error}", path.display()),
            }
        }
        fn visit(root: &Path, path: &Path, values: &mut serde_json::Map<String, Value>) {
            let entries = match std::fs::read_dir(path) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    values.insert(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        Value::Null,
                    );
                    return;
                }
                Err(error) => panic!(
                    "read current resource directory {}: {error}",
                    path.display()
                ),
            };
            for entry in entries {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    visit(root, &path, values);
                } else if matches!(
                    entry.file_name().to_str(),
                    Some("state.json" | "identity.json")
                ) {
                    values.insert(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        read(&path),
                    );
                }
            }
        }
        let mut values = serde_json::Map::new();
        for name in ["identity-map.json", "routes.json", "state.json"] {
            values.insert(name.to_owned(), read(&self.host_state.join(name)));
        }
        for name in ["projects", "identities", ".agent-collab"] {
            visit(&self.host_state, &self.host_state.join(name), &mut values);
        }
        Value::Object(values)
    }

    pub fn host_routes(&self) -> PathBuf {
        self.host_state.join(ROUTES_FILE)
    }

    pub fn host_log(&self) -> PathBuf {
        self.host_state.join(HOST_LOG)
    }

    pub fn stop_daemon(&mut self) {
        let socket = self.host_state.join("server.sock");
        let Some(mut child) = self.daemon.take() else {
            if socket.exists() {
                panic!("fixture socket exists without an owned daemon child");
            }
            return;
        };
        let child_pid = child.id() as i32;
        assert!(child_pid > 1, "fixture daemon pid is valid");
        if child
            .try_wait()
            .expect("poll owned fixture daemon")
            .is_none()
        {
            let result = unsafe { libc::kill(child_pid, libc::SIGTERM) };
            assert_eq!(result, 0, "terminate only fixture daemon pid {child_pid}");
        }
        child.wait().expect("reap owned fixture daemon");
        assert!(
            wait_until(Duration::from_secs(15), || !socket.exists()),
            "fixture daemon still owns its socket after stop"
        );
    }

    pub fn daemon_pid(&self) -> i32 {
        std::fs::read_to_string(self.host_state.join("server.pid"))
            .expect("read fixture daemon pid")
            .trim()
            .parse::<i32>()
            .expect("fixture daemon pid is numeric")
    }

    /// Pause only this fixture's daemon so a cancellation signal can be
    /// observed before or at a durable boundary. The guard always resumes the
    /// same exact PID on drop, including during a panic.
    pub fn pause_daemon(&self) -> DaemonPause {
        let pid = self.daemon_pid();
        assert!(pid > 1, "fixture daemon pid is valid");
        let result = unsafe { libc::kill(pid, libc::SIGSTOP) };
        assert_eq!(result, 0, "pause only fixture daemon pid {pid}");
        DaemonPause { pid }
    }

    pub fn restart_daemon(&mut self) {
        self.stop_daemon();
        std::fs::remove_file(self.host_state.join("DOWN")).ok();
        self.start_daemon();
    }

    /// Restart only this fixture daemon with one compile-time gated fault
    /// injection variable, used to prove public journal failure projections.
    pub fn restart_daemon_with_env(&mut self, key: &str, value: &str) {
        self.restart_daemon_with_envs(&[(key, value)]);
    }

    pub fn restart_daemon_with_envs(&mut self, values: &[(&str, &str)]) {
        self.stop_daemon();
        std::fs::remove_file(self.host_state.join("DOWN")).ok();
        let mut command = self.configured_command(&["serve"], None);
        command.envs(values.iter().copied());
        self.start_daemon_with(command);
    }

    /// Stop this fixture's daemon by exact PID so a request handler can be
    /// interrupted at a durable boundary without using the normal down path.
    pub fn kill_daemon(&self) {
        let pid = self.daemon_pid();
        assert!(pid > 1, "fixture daemon pid is valid");
        let result = unsafe { libc::kill(pid, libc::SIGTERM) };
        assert_eq!(result, 0, "terminate only fixture daemon pid {pid}");
        assert!(
            wait_until(Duration::from_secs(15), || {
                !self.host_state.join("server.sock").exists()
            }),
            "fixture daemon still owns its socket after kill"
        );
    }

    pub fn restart_after_external_stop(&mut self) {
        self.reap_daemon();
        std::fs::remove_file(self.host_state.join("DOWN")).ok();
        self.start_daemon();
    }

    pub fn restart_daemon_with_file_limit(&mut self, bytes: u64) {
        self.stop_daemon();
        std::fs::remove_file(self.host_state.join("DOWN")).ok();
        let mut command = self.configured_command(&["serve"], None);
        unsafe {
            command.pre_exec(move || {
                if libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                let limit = libc::rlimit {
                    rlim_cur: bytes,
                    rlim_max: bytes,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        self.start_daemon_with(command);
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub struct DaemonPause {
    pid: i32,
}

impl Drop for DaemonPause {
    fn drop(&mut self) {
        let _ = unsafe { libc::kill(self.pid, libc::SIGCONT) };
    }
}

impl Fixture {
    pub fn track_tmux_session(&self, session: impl Into<String>) {
        let target = session.into();
        let stable = String::from_utf8(
            tmux(
                &self.tmux_socket,
                &[
                    "display-message",
                    "-p",
                    "-t",
                    target.as_str(),
                    "#{session_id}",
                ],
            )
            .stdout,
        )
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or(target);
        self.owned_sessions.lock().unwrap().push(stable);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.reap_daemon();
        for session in self.owned_sessions.get_mut().unwrap().drain(..) {
            let _ = Command::new("tmux")
                .args([
                    "-S",
                    self.tmux_socket.to_str().unwrap_or_default(),
                    "kill-session",
                    "-t",
                    &session,
                ])
                .output();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A narrow native AppServer endpoint for testing the `context --provide`
/// public path. Registration and durable identity state remain owned by the
/// real Collab daemon; this endpoint only answers initialize and thread/read.
pub struct TestAppServer {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    state: Arc<Mutex<TestAppServerState>>,
    gate: Arc<ArchiveGate>,
}

#[derive(Clone)]
struct TestAppServerState {
    created_thread: Option<String>,
    created_cwd: String,
    created_turns: Vec<Value>,
    start_requests: usize,
    cwd: String,
    turns: Vec<Value>,
    effect: String,
    settings_requests: usize,
    archived: bool,
    archive_requests: usize,
    readback_requests: usize,
    /// Marker file name extracted from the challenge prompt, retained so a
    /// delayed completion can read the operation-owned marker.
    challenge_marker: Option<String>,
    /// Durable identity of the pending challenge turn for the seeded thread.
    /// Number of post-dispatch history reads observed by the fixture.
    challenge_reads: usize,
    /// Number of Create readiness challenge turns dispatched.
    readiness_requests: usize,
    /// Number of Update challenge turns dispatched.
    challenge_requests: usize,
}

#[derive(Default)]
struct ArchiveGate {
    inner: Mutex<ArchiveGateState>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct ArchiveGateState {
    archive_requests: usize,
    readback_requests: usize,
    release_archive: bool,
    release_readback: bool,
}

impl TestAppServer {
    pub fn start(root: &Path, session_id: &str, thread_id: &str) -> Self {
        Self::start_with_effect(root, session_id, thread_id, "ack_only")
    }

    pub fn start_with_effect(root: &Path, session_id: &str, thread_id: &str, effect: &str) -> Self {
        Self::start_with_effect_at(root, "test-appserver.sock", session_id, thread_id, effect)
    }

    pub fn start_with_effect_at(
        root: &Path,
        socket_name: &str,
        session_id: &str,
        thread_id: &str,
        effect: &str,
    ) -> Self {
        let socket = root.join(socket_name);
        let listener = UnixListener::bind(&socket).expect("bind test AppServer socket");
        listener
            .set_nonblocking(true)
            .expect("set test AppServer listener nonblocking");
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker_root = root.to_path_buf();
        let worker_session_id = session_id.to_owned();
        let worker_thread_id = thread_id.to_owned();
        let state = Arc::new(Mutex::new(TestAppServerState {
            created_thread: None,
            created_cwd: String::new(),
            created_turns: Vec::new(),
            start_requests: 0,
            cwd: root.to_string_lossy().into_owned(),
            turns: Vec::new(),
            effect: effect.to_owned(),
            settings_requests: 0,
            archived: false,
            archive_requests: 0,
            readback_requests: 0,
            challenge_marker: None,
            challenge_reads: 0,
            readiness_requests: 0,
            challenge_requests: 0,
        }));
        let worker_state = state.clone();
        let gate = Arc::new(ArchiveGate::default());
        let worker_gate = gate.clone();
        let worker = std::thread::spawn(move || {
            while !worker_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve_appserver_connection(
                        stream,
                        &worker_root,
                        &worker_session_id,
                        &worker_thread_id,
                        &worker_state,
                        &worker_gate,
                    ),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("test AppServer accept failed: {error}"),
                }
            }
        });
        Self {
            socket,
            stop,
            worker: Some(worker),
            state,
            gate,
        }
    }

    pub fn endpoint(&self) -> String {
        format!("unix://{}", self.socket.display())
    }

    pub fn settings_request_count(&self) -> usize {
        self.state.lock().unwrap().settings_requests
    }

    pub fn readiness_request_count(&self) -> usize {
        self.state.lock().unwrap().readiness_requests
    }

    pub fn challenge_request_count(&self) -> usize {
        self.state.lock().unwrap().challenge_requests
    }

    pub fn set_effect(&self, effect: &str) {
        self.state.lock().unwrap().effect = effect.to_owned();
    }

    pub fn start_request_count(&self) -> usize {
        self.state.lock().unwrap().start_requests
    }

    pub fn archive_request_count(&self) -> usize {
        self.gate.inner.lock().unwrap().archive_requests
    }

    pub fn readback_request_count(&self) -> usize {
        self.gate.inner.lock().unwrap().readback_requests
    }

    pub fn release_archive(&self) {
        let mut inner = self.gate.inner.lock().unwrap();
        inner.release_archive = true;
        self.gate.changed.notify_all();
    }

    pub fn release_readback(&self) {
        let mut inner = self.gate.inner.lock().unwrap();
        inner.release_readback = true;
        self.gate.changed.notify_all();
    }
}

impl Drop for TestAppServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.socket);
        if let Some(worker) = self.worker.take() {
            worker.join().expect("join test AppServer worker");
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

const CHALLENGE_MARKER_TOKEN: &str = "[[marker:";
/// Post-dispatch reads before a delayed challenge completes. The lifecycle
/// owner's initial window spends fewer reads, so its first response is pending
/// and the later same-operation readback is the one that observes completion.
const DELAYED_CHALLENGE_READS: usize = 4;

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn challenge_marker_from_prompt(prompt: &str) -> Option<String> {
    let start = prompt.find(CHALLENGE_MARKER_TOKEN)? + CHALLENGE_MARKER_TOKEN.len();
    let rest = &prompt[start..];
    let end = rest.find("]]")?;
    Some(rest[..end].to_owned())
}

fn read_challenge_marker(cwd: &str, marker_file: &str) -> Option<String> {
    std::fs::read_to_string(Path::new(cwd).join(marker_file)).ok()
}

fn challenge_envelope(cwd: &str, marker: &str) -> String {
    format!("post-update:{cwd}:{marker}")
}

/// Complete a delayed challenge only after enough post-dispatch reads. The
/// marker is read from the intended execution directory, so the fixture never
/// invents the secret.
fn complete_delayed_challenge(state: &mut TestAppServerState, created: bool) {
    state.challenge_reads = state.challenge_reads.saturating_add(1);
    if state.challenge_reads < DELAYED_CHALLENGE_READS {
        return;
    }
    let Some(marker_file) = state.challenge_marker.clone() else {
        return;
    };
    if created {
        let cwd = state.created_cwd.clone();
        let Some(marker) = read_challenge_marker(&cwd, &marker_file) else {
            return;
        };
        if let Some(turn) = state
            .created_turns
            .iter_mut()
            .find(|turn| turn["status"] == "inProgress")
        {
            turn["status"] = json!("completed");
            turn["completedAt"] = json!(now_secs());
            turn["items"] = json!([{
                "id": "create-challenge", "type": "agentMessage",
                "text": challenge_envelope(&cwd, &marker),
            }]);
        }
    } else {
        let cwd = state.cwd.clone();
        let Some(marker) = read_challenge_marker(&cwd, &marker_file) else {
            return;
        };
        if let Some(turn) = state
            .turns
            .iter_mut()
            .find(|turn| turn["status"] == "inProgress")
        {
            turn["status"] = json!("completed");
            turn["completedAt"] = json!(now_secs());
            turn["items"] = json!([{
                "id": "update-challenge", "type": "agentMessage",
                "text": challenge_envelope(&cwd, &marker),
            }]);
        }
    }
}

include!("context_operation_fixture/appserver_connection.rs");

fn read_appserver_frame(stream: &mut UnixStream) -> std::io::Result<Option<Vec<u8>>> {
    let mut header = [0_u8; 2];
    match stream.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut length = (header[1] & 0x7f) as u64;
    if length == 126 {
        let mut bytes = [0_u8; 2];
        stream.read_exact(&mut bytes)?;
        length = u16::from_be_bytes(bytes) as u64;
    } else if length == 127 {
        let mut bytes = [0_u8; 8];
        stream.read_exact(&mut bytes)?;
        length = u64::from_be_bytes(bytes);
    }
    let length = usize::try_from(length).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "frame length overflow")
    })?;
    let masked = header[1] & 0x80 != 0;
    let mut mask = [0_u8; 4];
    if masked {
        stream.read_exact(&mut mask)?;
    }
    let mut payload = vec![0_u8; length];
    stream.read_exact(&mut payload)?;
    if masked {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }
    Ok(Some(payload))
}

fn write_appserver_frame(stream: &mut UnixStream, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x81);
    match payload.len() {
        length if length < 126 => frame.push(length as u8),
        length if length <= u16::MAX as usize => {
            frame.push(126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)
}

pub struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    replies: Receiver<Result<Value, String>>,
    reader: Option<JoinHandle<()>>,
    executor_facts: Option<(String, String)>,
    desktop_host: Option<Arc<AtomicBool>>,
}

/// Stand in for the native Desktop host on one bridge pipe. The host keeps a
/// connection per client and answers every frame on it, so the shared bridge
/// service stays connected across its capability probe and its thread
/// verification.
fn serve_desktop_host(pipe: &Path, root: &Path) -> Arc<AtomicBool> {
    let listener = UnixListener::bind(pipe).expect("bind test host pipe");
    listener
        .set_nonblocking(true)
        .expect("set test host pipe nonblocking");
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = stop.clone();
    let host_root = root.to_string_lossy().into_owned();
    std::thread::spawn(move || {
        while !worker_stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if stream.set_nonblocking(false).is_err() {
                        continue;
                    }
                    let host_root = host_root.clone();
                    std::thread::spawn(move || loop {
                        let mut length = [0_u8; 4];
                        if stream.read_exact(&mut length).is_err() {
                            break;
                        }
                        let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
                        if stream.read_exact(&mut body).is_err() {
                            break;
                        }
                        let request: Value = serde_json::from_slice(&body).unwrap_or_default();
                        let response = match request["method"].as_str() {
                            Some("tools/list") => json!({
                                "id": request["id"],
                                "result": {"tools":[
                                    {"name":"read_thread","namespace":"codex_app"},
                                    {"name":"send_message_to_thread","namespace":"codex_app"}
                                ]}
                            }),
                            Some("tools/call") if request["params"]["tool"] == "read_thread" => {
                                let id = request["params"]["arguments"]["threadId"]
                                    .as_str()
                                    .unwrap_or_default();
                                json!({
                                    "id": request["id"],
                                    "result": {
                                        "success": true,
                                        "contentItems": [{
                                            "type": "inputText",
                                            "text": serde_json::to_string(&json!({
                                                "schemaVersion": 1,
                                                "thread": {"id": id, "cwd": host_root, "status": {"type":"idle"}},
                                                "turns": [{"id":"observed-turn","status":"completed"}]
                                            })).expect("serialize host thread")
                                        }]
                                    }
                                })
                            }
                            _ => {
                                json!({"id": request["id"], "result": {"success": true, "contentItems": []}})
                            }
                        };
                        let bytes = serde_json::to_vec(&response).expect("serialize host reply");
                        if stream
                            .write_all(&(bytes.len() as u32).to_le_bytes())
                            .is_err()
                            || stream.write_all(&bytes).is_err()
                            || stream.flush().is_err()
                        {
                            break;
                        }
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    stop
}

impl Mcp {
    pub fn start(fixture: &Fixture, pane: Option<&Pane>) -> Self {
        let mut command = Command::new(collab_test_mcp_binary());
        command
            .current_dir(&fixture.root)
            .env("COLLAB_STATE_DIR", &fixture.host_state)
            .env("CODEX_HOME", fixture.root.join("home"))
            .env_remove("COLLAB_APPSERVER_SOCKET")
            .env_remove("CODEX_APP_SERVER_SOCKET")
            .env_remove("COLLAB_APPSERVER_NAMESPACE")
            .env_remove("COLLAB_WORKER")
            .env_remove("DSH_SESSION_ID")
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex TUI")
            .env("COLLAB_BIN", &fixture.binary)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(pane) = pane {
            command
                .env(
                    "TMUX",
                    format!("{},{},0", fixture.tmux_socket.display(), pane.server_pid),
                )
                .env("TMUX_PANE", &pane.pane_id)
                .env("CODEX_SESSION_ID", &pane.session_anchor)
                .env("CODEX_THREAD_ID", &pane.thread_anchor);
        } else {
            command
                .env_remove("TMUX")
                .env_remove("TMUX_PANE")
                .env_remove("CODEX_SESSION_ID")
                .env_remove("CODEX_THREAD_ID");
        }
        Self::spawn(command, None, None)
    }

    /// The directly launched managed Desktop shape: no launcher wrapper runs
    /// beside it, so the adapter resolves the session from the persisted
    /// enrollment for this host pipe and project. `_meta` still carries the
    /// executor thread, exactly as the host sends it.
    pub fn start_with_executor_facts(fixture: &Fixture, session: &str, thread: &str) -> Self {
        let mut command = Command::new(collab_test_mcp_binary());
        command
            .current_dir(&fixture.root)
            .env("COLLAB_STATE_DIR", &fixture.host_state)
            .env("CODEX_HOME", fixture.root.join("home"))
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex Desktop")
            .env("CODEX_SESSION_ID", session)
            .env("CODEX_APP_TOOLS_PIPE_PATH", fixture.root.join("host.pipe"))
            .env("COLLAB_BIN", &fixture.binary)
            .env_remove("COLLAB_APPSERVER_SOCKET")
            .env_remove("CODEX_APP_SERVER_SOCKET")
            .env_remove("COLLAB_APPSERVER_NAMESPACE")
            .env_remove("DSH_SESSION_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Self::spawn(command, Some((session.to_owned(), thread.to_owned())), None)
    }

    pub fn start_managed_desktop(fixture: &Fixture, pipe: &Path, thread: &str) -> Self {
        Self::start_managed_desktop_with_environment_facts(fixture, pipe, None, thread)
    }

    pub fn start_managed_desktop_without_bridge(
        fixture: &Fixture,
        pipe: &Path,
        session: Option<&str>,
        thread: &str,
    ) -> Self {
        Self::launch_managed_desktop(fixture, pipe, session, thread, false)
    }

    pub fn start_managed_desktop_with_environment_facts(
        fixture: &Fixture,
        pipe: &Path,
        session: Option<&str>,
        thread: &str,
    ) -> Self {
        Self::launch_managed_desktop(fixture, pipe, session, thread, true)
    }

    fn launch_managed_desktop(
        fixture: &Fixture,
        pipe: &Path,
        session: Option<&str>,
        thread: &str,
        serve_host: bool,
    ) -> Self {
        let script =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/collab-desktop-mcp.mjs");
        // A missing bridge needs no listener. Do not create the host pipe: the
        // wrapper's startup check must remain bounded and fail closed.
        let desktop_host = serve_host.then(|| serve_desktop_host(pipe, &fixture.root));
        std::thread::sleep(Duration::from_millis(50));
        if !serve_host {
            std::fs::remove_file(pipe).ok();
        }
        let mut command = Command::new("node");
        command
            .current_dir(&fixture.root)
            .arg(script)
            .env("COLLAB_STATE_DIR", &fixture.host_state)
            .env("CODEX_HOME", fixture.root.join("home"))
            .env("COLLAB_BIN", &fixture.binary)
            .env("COLLAB_MCP_BIN", collab_test_mcp_binary())
            .env("CODEX_INTERNAL_ORIGINATOR_OVERRIDE", "Codex")
            .env("CODEX_APP_TOOLS_PIPE_PATH", pipe)
            .env("CODEX_MCP_NODE_PATH", "node")
            .env_remove("CODEX_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("CODEX_APP_SERVER_SOCKET")
            .env_remove("COLLAB_APPSERVER_NAMESPACE")
            .env_remove("COLLAB_APPSERVER_SOCKET")
            .env_remove("DSH_SESSION_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(session) = session {
            command.env("CODEX_SESSION_ID", session);
        }
        Self::spawn(
            command,
            Some((session.unwrap_or_default().to_owned(), thread.to_owned())),
            desktop_host,
        )
    }

    fn spawn(
        mut command: Command,
        executor_facts: Option<(String, String)>,
        desktop_host: Option<Arc<AtomicBool>>,
    ) -> Self {
        let mut child = command.spawn().expect("launch MCP process");
        let stdin = child.stdin.take().expect("MCP stdin");
        let stdout = child.stdout.take().expect("MCP stdout");
        let (sender, replies) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let reply = line.map_err(|error| error.to_string()).and_then(|line| {
                    serde_json::from_str(&line).map_err(|error| error.to_string())
                });
                if sender.send(reply).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin: Some(stdin),
            replies,
            reader: Some(reader),
            executor_facts,
            desktop_host,
        }
    }

    /// Send tool-call params verbatim so a test can exercise adapter-only
    /// request fields exactly as a client would send them.
    pub fn call_tool_raw_params(&mut self, id: u64, params: Value) -> Value {
        let stdin = self.stdin.as_mut().expect("MCP stdin is open");
        serde_json::to_writer(
            &mut *stdin,
            &json!({
                "jsonrpc":"2.0",
                "id":id,
                "method":"tools/call",
                "params":params
            }),
        )
        .expect("serialize MCP request");
        writeln!(stdin).expect("write MCP request");
        stdin.flush().expect("flush MCP request");
        let reply = self
            .replies
            .recv_timeout(Duration::from_secs(30))
            .expect("MCP returns a bounded response")
            .expect("MCP returns valid JSON");
        assert_eq!(reply["id"], id, "{reply}");
        reply["result"].clone()
    }

    pub fn call_tool(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        let meta = self
            .executor_facts
            .as_ref()
            .map(|(_, thread)| {
                json!({
                    "openai/threadId":thread,
                    "x-codex-turn-metadata":{"thread_id":thread}
                })
            })
            .unwrap_or(Value::Null);
        self.call_tool_with_meta(id, name, arguments, meta)
    }

    pub fn call_tool_with_meta(
        &mut self,
        id: u64,
        name: &str,
        arguments: Value,
        meta: Value,
    ) -> Value {
        let stdin = self.stdin.as_mut().expect("MCP stdin is open");
        serde_json::to_writer(
            &mut *stdin,
            &json!({
                "jsonrpc":"2.0",
                "id":id,
                "method":"tools/call",
                "params":{"name":name,"arguments":arguments,"_meta":meta}
            }),
        )
        .expect("serialize MCP request");
        writeln!(stdin).expect("write MCP request");
        stdin.flush().expect("flush MCP request");
        let reply = self
            .replies
            .recv_timeout(Duration::from_secs(30))
            .expect("MCP returns a bounded response")
            .expect("MCP returns valid JSON");
        assert_eq!(reply["id"], id, "{reply}");
        reply["result"].clone()
    }

    pub fn send_context(&mut self, id: u64, arguments: Value) {
        let stdin = self.stdin.as_mut().expect("MCP stdin is open");
        serde_json::to_writer(
            &mut *stdin,
            &json!({
                "jsonrpc":"2.0",
                "id":id,
                "method":"tools/call",
                "params":{"name":"collab_context","arguments":arguments,"_meta":self.executor_facts.as_ref().map(|(session, thread)| json!({
                    "openai/threadId":thread,
                    "x-codex-turn-metadata":{"thread_id":thread}
                })).unwrap_or(Value::Null)}
            }),
        )
        .expect("serialize MCP request");
        writeln!(stdin).expect("write MCP request");
        stdin.flush().expect("flush MCP request");
    }

    pub fn cancel(&mut self, id: u64) {
        let stdin = self.stdin.as_mut().expect("MCP stdin is open");
        serde_json::to_writer(
            &mut *stdin,
            &json!({
                "jsonrpc":"2.0",
                "method":"notifications/cancelled",
                "params":{
                    "requestId":id,
                    "reason":"fixture cancellation boundary"
                }
            }),
        )
        .expect("serialize MCP cancellation");
        writeln!(stdin).expect("write MCP cancellation");
        stdin.flush().expect("flush MCP cancellation");
    }

    pub fn recv_reply(&mut self, timeout: Duration) -> Result<Value, String> {
        let reply = self
            .replies
            .recv_timeout(timeout)
            .map_err(|error| format!("MCP reply timeout: {error}"))?
            .map_err(|error| format!("MCP reply read failed: {error}"))?;
        Ok(reply)
    }

    pub fn call_context(&mut self, id: u64, arguments: Value) -> Value {
        self.send_context(id, arguments);
        let reply = self
            .recv_reply(Duration::from_secs(30))
            .expect("MCP returns a bounded response");
        assert_eq!(reply["id"], id, "{reply}");
        reply["result"].clone()
    }

    pub fn finish(mut self) {
        if let Some(host) = self.desktop_host.take() {
            host.store(true, Ordering::Relaxed);
        }
        self.stdin.take();
        let status = self.child.wait().expect("wait for MCP process");
        assert!(status.success(), "MCP process must exit cleanly: {status}");
        if let Some(reader) = self.reader.take() {
            reader.join().expect("join MCP stdout reader");
        }
    }
}

pub fn tmux(socket: &Path, args: &[&str]) -> Output {
    let output = Command::new("tmux")
        .arg("-S")
        .arg(socket)
        .args(args)
        .output()
        .expect("run isolated tmux");
    assert!(
        output.status.success(),
        "tmux {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

pub fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    predicate()
}

/// One acknowledged production barrier. `release` unblocks the paused real
/// process so the test can assert the durable state before continuing.
pub struct Barrier {
    pub operation_id: String,
    pub boundary: String,
    pub pid: u32,
    pub nested_command_id: Option<String>,
    pub nested_operation_id: Option<String>,
    release: std::os::unix::net::UnixStream,
}

impl Barrier {
    pub fn release(self) {
        self.respond("release");
    }

    pub fn respond(mut self, reply: &str) {
        let _ = writeln!(self.release, "{reply}");
        let _ = self.release.flush();
    }
}
