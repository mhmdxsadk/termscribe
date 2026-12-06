//! End-to-end tests. Each one runs the real relay with a real zsh on a pseudo-terminal.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use termscribe::format::{ALT_SCREEN_NOTE, FormatOptions};
use termscribe::input::COPY_TRIGGER;
use termscribe::ipc::{Request, Response, request};
use termscribe::transcript::Selection;

const PROMPT: &str = "PROMPT> ";
const WAIT: Duration = Duration::from_secs(15);

struct Session {
    _home: tempfile::TempDir,
    home: PathBuf,
    clipboard_file: PathBuf,
    socket: PathBuf,
    output: Arc<Mutex<Vec<u8>>>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

fn zsh_available() -> bool {
    Path::new("/bin/zsh").exists()
}

/// The `.zshrc` a session gets unless a test supplies its own.
const DEFAULT_ZSHRC: &str = "PROMPT='PROMPT> '\nRPROMPT=\n";

impl Session {
    fn start() -> Self {
        Self::start_with(&[], &[])
    }

    /// Starts `termscribe relay` the way a terminal would, with a fresh home directory. `files`
    /// are the user's startup files, as paths under the home directory. Without a `.zshrc` among
    /// them the session gets `DEFAULT_ZSHRC`.
    fn start_with(files: &[(&str, &str)], extra_env: &[(&str, &str)]) -> Self {
        let home = tempfile::tempdir().expect("temp dir");
        // Resolve symlinks so that HOME, the working directory and zsh's `$PWD` all agree.
        let home_path = home.path().canonicalize().expect("canonical temp dir");
        if !files.iter().any(|(name, _)| *name == ".zshrc") {
            std::fs::write(home_path.join(".zshrc"), DEFAULT_ZSHRC).expect("write zshrc");
        }
        for (name, content) in files {
            let path = home_path.join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create dirs");
            std::fs::write(path, content).expect("write startup file");
        }
        let clipboard_file = home_path.join("clipboard.txt");

        let bin = PathBuf::from(env!("CARGO_BIN_EXE_termscribe"));
        let bin_dir = bin.parent().expect("bin dir").to_path_buf();
        let path = format!(
            "{}:{}",
            bin_dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let mut command = CommandBuilder::new(&bin);
        command.arg("relay");
        command.env("SHELL", "/bin/zsh");
        command.env("HOME", &home_path);
        command.env("PWD", &home_path);
        command.cwd(&home_path);
        command.env("PATH", path);
        command.env("TERM", "xterm-256color");
        command.env("TERMSCRIBE_CLIPBOARD_FILE", &clipboard_file);
        for name in [
            "ZDOTDIR",
            "TERMSCRIBE_SOCKET",
            "TERMSCRIBE_USER_ZDOTDIR",
            "TERMSCRIBE_BIN",
            "TERMSCRIBE_DISABLED",
            "TERM_PROGRAM",
            "GHOSTTY_RESOURCES_DIR",
        ] {
            command.env_remove(name);
        }
        for (name, value) in extra_env {
            command.env(name, value);
        }
        let child = pair.slave.spawn_command(command).expect("spawn relay");
        drop(pair.slave);

        let output = Arc::new(Mutex::new(Vec::new()));
        let mut reader = pair.master.try_clone_reader().expect("reader");
        thread::spawn({
            let output = Arc::clone(&output);
            move || {
                let mut buf = [0u8; 8192];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    output.lock().unwrap().extend_from_slice(&buf[..n]);
                }
            }
        });
        let writer = pair.master.take_writer().expect("writer");

        let mut session = Self {
            _home: home,
            home: home_path,
            clipboard_file,
            socket: PathBuf::new(),
            output,
            writer,
            child,
            _master: pair.master,
        };
        session.wait_for_text(PROMPT, 0);
        let reply = session.run("echo SOCK=$TERMSCRIBE_SOCKET");
        let at = reply.rfind("SOCK=/").expect("socket path in output") + "SOCK=".len();
        let socket: String = reply[at..]
            .chars()
            .take_while(|c| !c.is_control())
            .collect();
        session.socket = PathBuf::from(socket);
        session
    }

    fn len(&self) -> usize {
        self.output.lock().unwrap().len()
    }

    fn text_from(&self, start: usize) -> String {
        let output = self.output.lock().unwrap();
        String::from_utf8_lossy(&output[start.min(output.len())..]).into_owned()
    }

    /// Waits until `needle` appears after byte `start`. Returns the text up to and including it.
    fn wait_for_text(&self, needle: &str, start: usize) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = self.text_from(start);
            if let Some(at) = text.find(needle) {
                return text[..at + needle.len()].to_string();
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {needle:?}; saw {text:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).expect("write to pty");
        self.writer.flush().expect("flush pty");
    }

    /// Types a command and waits for the next prompt. Returns what the terminal showed.
    fn run(&mut self, command: &str) -> String {
        self.run_until(command, PROMPT)
    }

    /// Like `run`, for a shell whose prompt is `prompt`.
    fn run_until(&mut self, command: &str, prompt: &str) -> String {
        let start = self.len();
        self.send(format!("{command}\n").as_bytes());
        // The first prompt after the echoed command marks completion.
        let echoed = self.wait_for_text("\n", start);
        let shown = self.wait_for_text(prompt, start + echoed.len());
        // Give the relay a moment to handle the end mark that precedes the prompt.
        thread::sleep(Duration::from_millis(30));
        shown
    }

    fn markdown(&self, selection: Selection) -> String {
        self.markdown_with(selection, true, true)
    }

    fn markdown_with(&self, selection: Selection, show_status: bool, show_cwd: bool) -> String {
        let reply = request(
            &self.socket,
            &Request::Render {
                selection,
                show_status,
                show_cwd,
                keep_ansi: false,
            },
        )
        .expect("render request");
        match reply {
            Response::Rendered { markdown, .. } => markdown,
            other => panic!("unexpected reply {other:?}"),
        }
    }

    fn clipboard(&self) -> Option<String> {
        std::fs::read_to_string(&self.clipboard_file).ok()
    }

    fn wait_for_clipboard(&self) -> String {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(text) = self.clipboard() {
                if !text.is_empty() {
                    return text;
                }
            }
            assert!(Instant::now() < deadline, "clipboard was never written");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.writer.write_all(b"exit\n");
        let _ = self.writer.flush();
        thread::sleep(Duration::from_millis(100));
        let _ = self.child.kill();
    }
}

macro_rules! require_zsh {
    () => {
        if !zsh_available() {
            eprintln!("skipping: /bin/zsh not found");
            return;
        }
    };
}

#[test]
fn records_commands_and_their_output() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo hello");
    s.run("printf 'a\\nb\\n'");
    s.run("true");
    let markdown = s.markdown(Selection::SinceBoundary);
    let expected = "\
```
~ $ echo SOCK=$TERMSCRIBE_SOCKET
SOCK=@PATH@
$ echo hello
hello
$ printf 'a\\nb\\n'
a
b
$ true
```
";
    let expected = expected.replace("@PATH@", &s.socket.display().to_string());
    assert_eq!(markdown, expected);
}

#[test]
fn output_without_a_trailing_newline_is_kept_whole() {
    require_zsh!();
    let mut s = Session::start();
    s.run("printf hello");
    assert!(
        s.markdown(Selection::Last(1))
            .ends_with("$ printf hello\nhello\n```\n"),
        "got {:?}",
        s.markdown(Selection::Last(1))
    );
}

#[test]
fn failed_and_interrupted_commands_show_their_status() {
    require_zsh!();
    let mut s = Session::start();
    s.run("ls /definitely/not/here");
    let start = s.len();
    s.send(b"sleep 30\n");
    s.wait_for_text("\n", start);
    thread::sleep(Duration::from_millis(300));
    s.send(&[0x03]);
    s.wait_for_text(PROMPT, start + 10);
    thread::sleep(Duration::from_millis(50));
    let markdown = s.markdown(Selection::Last(2));
    assert!(markdown.contains("$ ls /definitely/not/here"), "{markdown}");
    assert!(markdown.contains("No such file or directory"), "{markdown}");
    assert!(
        markdown.contains("[exit 1]") || markdown.contains("[exit 2]"),
        "{markdown}"
    );
    assert!(markdown.contains("$ sleep 30"), "{markdown}");
    assert!(markdown.contains("[exit 130]"), "{markdown}");
    let quiet = s.markdown_with(Selection::Last(2), false, true);
    assert!(!quiet.contains("[exit"), "{quiet}");
}

#[test]
fn a_line_zsh_rejects_is_recorded_with_its_error() {
    require_zsh!();
    let mut s = Session::start();
    s.run("cd /");
    s.run("export TOKEN=<TOKEN from file>");
    s.run("true");
    let markdown = s.markdown(Selection::Last(3));
    let expected = "\
```
~ $ cd /
/ $ export TOKEN=<TOKEN from file>
zsh: parse error near `\\n'
[exit 1]
$ true
```
";
    assert_eq!(markdown, expected);
}

#[test]
fn a_rejected_line_typed_key_by_key_is_recorded_the_same_way() {
    require_zsh!();
    let mut s = Session::start();
    let start = s.len();
    for key in "export TOKEN=<TOKEN from file>".bytes() {
        s.send(&[key]);
        thread::sleep(Duration::from_millis(3));
    }
    s.send(b"\r");
    s.wait_for_text(PROMPT, start + 40);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(
        s.markdown(Selection::Last(1)),
        "```\n~ $ export TOKEN=<TOKEN from file>\nzsh: parse error near `\\n'\n[exit 1]\n```\n"
    );
}

#[test]
fn a_rejected_line_with_a_leading_space_stays_out_when_histignorespace_is_set() {
    require_zsh!();
    let mut s = Session::start_with(
        &[(
            ".zshrc",
            "PROMPT='PROMPT> '\nRPROMPT=\nsetopt histignorespace\n",
        )],
        &[],
    );
    s.run(" echo )");
    s.run("true");
    let markdown = s.markdown(Selection::Last(2));
    assert!(markdown.ends_with("$ true\n```\n"), "{markdown}");
    assert!(!markdown.contains("echo )"), "{markdown}");
    assert!(!markdown.contains("parse error"), "{markdown}");
}

#[test]
fn lines_that_print_nothing_and_run_nothing_are_not_recorded() {
    require_zsh!();
    let mut s = Session::start_with(
        &[(
            ".zshrc",
            "PROMPT='PROMPT> '\nRPROMPT=\nsetopt interactive_comments\n",
        )],
        &[],
    );
    s.run("# only a comment");
    s.run("");
    s.run("true");
    let markdown = s.markdown(Selection::Last(2));
    assert!(markdown.ends_with("$ true\n```\n"), "{markdown}");
    assert!(!markdown.contains("only a comment"), "{markdown}");
    assert!(!markdown.contains("[exit"), "{markdown}");
}

#[test]
fn a_rejected_line_over_several_lines_keeps_only_the_final_error() {
    require_zsh!();
    let mut s = Session::start();
    let start = s.len();
    s.send(b"echo 'a\n");
    s.wait_for_text("quote> ", start);
    let start = s.len();
    s.send(b"b' )\n");
    s.wait_for_text(PROMPT, start);
    thread::sleep(Duration::from_millis(50));
    let markdown = s.markdown(Selection::Last(1));
    assert_eq!(
        markdown,
        "```\n~ $ echo 'a\n> b' )\nzsh: parse error near `)'\n[exit 1]\n```\n"
    );
}

#[test]
fn the_working_directory_shows_when_it_changes() {
    require_zsh!();
    let mut s = Session::start();
    s.run("mkdir 'a;b%c d'");
    s.run("cd 'a;b%c d'");
    s.run("echo here");
    let markdown = s.markdown(Selection::Last(3));
    assert_eq!(
        markdown,
        "```\n~ $ mkdir 'a;b%c d'\n$ cd 'a;b%c d'\n~/a;b%c d $ echo here\nhere\n```\n"
    );
    let plain = s.markdown_with(Selection::Last(3), true, false);
    assert_eq!(
        plain,
        "```\n$ mkdir 'a;b%c d'\n$ cd 'a;b%c d'\n$ echo here\nhere\n```\n"
    );
}

#[test]
fn full_screen_output_is_replaced_by_a_note() {
    require_zsh!();
    let mut s = Session::start();
    s.run("printf 'before\\n\\033[?1049h\\x53ECRET\\033[?1049lafter\\n'");
    let markdown = s.markdown(Selection::Last(1));
    assert!(markdown.contains("before\nafter"), "{markdown}");
    assert!(markdown.contains(ALT_SCREEN_NOTE), "{markdown}");
    assert!(!markdown.contains("SECRET"), "{markdown}");
}

#[test]
fn progress_bars_keep_only_their_last_state() {
    require_zsh!();
    let mut s = Session::start();
    s.run("printf '10%%\\r50%%\\r100%%\\ndone\\n'");
    let markdown = s.markdown(Selection::Last(1));
    assert!(markdown.ends_with("100%\ndone\n```\n"), "{markdown}");
}

#[test]
fn commands_starting_with_a_space_are_not_recorded_when_histignorespace_is_set() {
    require_zsh!();
    let mut s = Session::start();
    s.run("setopt histignorespace");
    s.run(" echo top-secret");
    s.run("echo visible");
    let markdown = s.markdown(Selection::All);
    assert!(!markdown.contains("top-secret"), "{markdown}");
    assert!(markdown.contains("$ echo visible"), "{markdown}");
}

#[test]
fn the_termscribe_command_never_appears_in_a_transcript() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo one");
    let shown = s.run("termscribe --stdout");
    assert!(shown.contains("$ echo one"), "{shown}");
    s.run("echo two");
    let markdown = s.markdown(Selection::All);
    assert!(!markdown.contains("termscribe --stdout"), "{markdown}");
    assert!(markdown.contains("$ echo two"), "{markdown}");
}

#[test]
fn clear_starts_a_new_transcript_without_forgetting_history() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo old");
    s.run("termscribe --clear");
    s.run("echo new");
    let since = s.markdown(Selection::SinceBoundary);
    assert!(since.contains("$ echo new"), "{since}");
    assert!(!since.contains("echo old"), "{since}");
    assert!(s.markdown(Selection::All).contains("$ echo old"));
    assert!(s.markdown(Selection::Last(5)).contains("$ echo old"));
}

#[test]
fn clearing_the_screen_at_a_prompt_starts_a_new_transcript() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo old");
    let start = s.len();
    // Ghostty sends a form feed after Cmd+K clears the screen at a prompt. Ctrl+L sends the same.
    s.send(&[0x0c]);
    s.wait_for_text(PROMPT, start);
    thread::sleep(Duration::from_millis(50));
    s.run("echo new");
    let since = s.markdown(Selection::SinceBoundary);
    assert!(since.contains("$ echo new"), "{since}");
    assert!(!since.contains("echo old"), "{since}");
    assert!(s.markdown(Selection::All).contains("$ echo old"));
    assert!(s.markdown(Selection::Last(5)).contains("$ echo old"));
}

#[test]
fn the_clear_command_starts_a_new_transcript_and_is_not_part_of_it() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo old");
    s.run("clear");
    s.run("echo new");
    let since = s.markdown(Selection::SinceBoundary);
    assert_eq!(since, "```\n~ $ echo new\nnew\n```\n");
    assert!(s.markdown(Selection::All).contains("$ clear"));
}

#[test]
fn full_screen_programs_erasing_their_own_screen_do_not_move_the_boundary() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo kept");
    s.run("printf '\\033[?1049h\\033[2J\\033[?1049l'");
    let since = s.markdown(Selection::SinceBoundary);
    assert!(since.contains("$ echo kept"), "{since}");
}

#[test]
fn nested_shells_fold_into_the_outer_command() {
    require_zsh!();
    let mut s = Session::start();
    s.run("zsh -i");
    s.run("echo from inside");
    s.run("exit");
    let markdown = s.markdown(Selection::Last(1));
    assert!(markdown.starts_with("```\n~ $ zsh -i"), "{markdown}");
    assert!(markdown.contains("from inside"), "{markdown}");
}

#[test]
fn sessions_do_not_share_commands() {
    require_zsh!();
    let mut a = Session::start();
    let mut b = Session::start();
    a.run("echo only-in-a");
    b.run("echo only-in-b");
    let from_a = a.markdown(Selection::All);
    let from_b = b.markdown(Selection::All);
    assert!(from_a.contains("only-in-a") && !from_a.contains("only-in-b"));
    assert!(from_b.contains("only-in-b") && !from_b.contains("only-in-a"));
    assert_ne!(a.socket, b.socket);
}

#[test]
fn the_shortcut_at_a_prompt_copies_and_shows_a_message() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo copy-me");
    let start = s.len();
    s.send(COPY_TRIGGER);
    s.wait_for_text("Copied", start);
    let clipboard = s.wait_for_clipboard();
    assert!(clipboard.contains("$ echo copy-me"), "{clipboard}");
    // The shortcut leaves nothing in the shell's input line or history.
    let markdown = s.markdown(Selection::All);
    assert!(!markdown.contains("$ termscribe"), "{markdown}");
}

#[test]
fn the_shortcut_during_a_command_copies_quietly() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo before-sleep");
    let start = s.len();
    s.send(b"sleep 2\n");
    s.wait_for_text("\n", start);
    thread::sleep(Duration::from_millis(300));
    let before_shortcut = s.len();
    s.send(COPY_TRIGGER);
    let clipboard = s.wait_for_clipboard();
    assert!(clipboard.contains("$ echo before-sleep"), "{clipboard}");
    assert!(!s.text_from(before_shortcut).contains("Copied"));
    s.wait_for_text(PROMPT, start + 10);
}

#[test]
fn the_shortcut_inside_a_shell_started_by_a_command_includes_that_command() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo before-nested");
    // Like `su`: the command keeps running until the inner shell exits.
    let start = s.len();
    s.send(b"zsh -f\n");
    thread::sleep(Duration::from_millis(500));
    s.send(b"echo typed-inside\n");
    s.wait_for_text("typed-inside\r\n", start + 10);
    s.send(COPY_TRIGGER);
    let clipboard = s.wait_for_clipboard();
    assert!(clipboard.contains("$ echo before-nested"), "{clipboard}");
    assert!(clipboard.contains("$ zsh -f"), "{clipboard}");
    assert!(clipboard.contains("typed-inside"), "{clipboard}");
    s.send(b"exit\n");
    s.wait_for_text(PROMPT, start + 10);
}

#[test]
fn ghostty_integration_is_loaded_inside_the_relay_and_stays_out_of_transcripts() {
    require_zsh!();
    let resources = "/Applications/Ghostty.app/Contents/Resources/ghostty";
    if !Path::new(resources)
        .join("shell-integration/zsh/ghostty-integration")
        .exists()
    {
        eprintln!("skipping: Ghostty is not installed");
        return;
    }
    let mut s = Session::start_with(&[], &[("GHOSTTY_RESOURCES_DIR", resources)]);
    let shown = s.run("echo ${+_ghostty_state}");
    assert!(
        shown.contains("]133;C\x07"),
        "Ghostty integration did not load: {shown:?}"
    );
    let shown = s.run("echo marks-pass-through");
    // Ghostty's own prompt marks still reach the terminal.
    assert!(shown.contains("\x1b]133;"), "no OSC 133 in {shown:?}");
    let markdown = s.markdown(Selection::Last(1));
    assert_eq!(
        markdown,
        "```\n~ $ echo marks-pass-through\nmarks-pass-through\n```\n"
    );
}

#[test]
fn doctor_reaches_the_session_and_stays_out_of_the_transcript() {
    require_zsh!();
    let mut s = Session::start();
    s.run("echo one");
    let report = s.run("termscribe doctor");
    assert!(report.contains("ok    session"), "{report}");
    assert!(report.contains("ok    launch"), "{report}");
    let markdown = s.markdown(Selection::All);
    assert!(!markdown.contains("doctor"), "{markdown}");
    assert!(markdown.contains("$ echo one"), "{markdown}");
}

/// A startup-file line that records which `ZDOTDIR` the file saw.
fn traced(stage: &str) -> String {
    format!(r#"print -r -- "{stage} zd=[${{ZDOTDIR-unset}}]" >> "$HOME/trace""#)
}

impl Session {
    fn trace(&self) -> String {
        std::fs::read_to_string(self.home.join("trace")).unwrap_or_default()
    }
}

#[test]
fn the_users_startup_files_run_in_order_and_see_no_shim() {
    require_zsh!();
    let rc = format!("{DEFAULT_ZSHRC}{}\n", traced("rc"));
    let (env, profile, login) = (traced("env"), traced("profile"), traced("login"));
    let mut s = Session::start_with(
        &[
            (".zshenv", &env),
            (".zprofile", &profile),
            (".zshrc", &rc),
            (".zlogin", &login),
        ],
        &[],
    );
    assert_eq!(
        s.trace(),
        "env zd=[unset]\nprofile zd=[unset]\nrc zd=[unset]\nlogin zd=[unset]\n"
    );
    // Once the shell is up, ZDOTDIR is the user's own again.
    let shown = s.run("echo ZD=${ZDOTDIR-unset}");
    assert!(shown.contains("ZD=unset"), "{shown}");
    s.run("echo recorded");
    assert_eq!(
        s.markdown(Selection::Last(1)),
        "```\n~ $ echo recorded\nrecorded\n```\n"
    );
}

#[test]
fn a_zdotdir_set_in_zshenv_is_honoured() {
    require_zsh!();
    let rc = format!("{DEFAULT_ZSHRC}{}\n", traced("rc"));
    let profile = traced("profile");
    let mut s = Session::start_with(
        &[
            (".zshenv", "export ZDOTDIR=\"$HOME/.config/zsh\"\n"),
            (".config/zsh/.zshrc", &rc),
            (".config/zsh/.zprofile", &profile),
        ],
        &[],
    );
    let moved = format!("[{}/.config/zsh]", s.home.display());
    assert_eq!(s.trace(), format!("profile zd={moved}\nrc zd={moved}\n"));
    let shown = s.run("echo ZD=$ZDOTDIR");
    assert!(
        shown.contains(&format!("ZD={}/.config/zsh", s.home.display())),
        "{shown}"
    );
    s.run("echo still-recorded");
    assert!(
        s.markdown(Selection::Last(1)).contains("still-recorded"),
        "commands are recorded"
    );
}

impl Session {
    /// What `$HISTFILE` is in a plain interactive zsh with this session's home and startup files,
    /// that is, without termscribe. `None` when zsh sets no history file.
    fn plain_histfile(&self) -> Option<String> {
        let output = std::process::Command::new("/bin/zsh")
            .args(["-i", "-c", "print -r -- HF=$HISTFILE"])
            .env("HOME", &self.home)
            .env("TERM", "xterm-256color")
            .env_remove("ZDOTDIR")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run plain zsh");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let value = stdout
            .lines()
            .find_map(|line| line.strip_prefix("HF="))?
            .to_string();
        (!value.is_empty()).then_some(value)
    }

    fn histfile(&mut self) -> String {
        let shown = self.run("print -r -- HF=[$HISTFILE]");
        let at = shown.rfind("HF=[").expect("HISTFILE in output") + "HF=[".len();
        shown[at..].chars().take_while(|&c| c != ']').collect()
    }
}

#[test]
fn history_goes_to_the_same_file_as_in_plain_zsh() {
    require_zsh!();
    // macOS's /etc/zshrc sets HISTFILE from ZDOTDIR, which the shim owns while it runs.
    let mut s = Session::start();
    let Some(expected) = s.plain_histfile() else {
        eprintln!("skipping: plain zsh sets no HISTFILE here");
        return;
    };
    assert_eq!(s.histfile(), expected);
    assert!(
        !expected.contains(".zdot"),
        "plain zsh must not point into the shim: {expected}"
    );
}

#[test]
fn earlier_history_is_available_in_a_session() {
    require_zsh!();
    let mut s = Session::start_with(&[(".zsh_history", "echo from-before\n")], &[]);
    if s.plain_histfile().is_none() {
        eprintln!("skipping: plain zsh sets no HISTFILE here");
        return;
    }
    let shown = s.run("fc -l 1");
    assert!(shown.contains("echo from-before"), "{shown}");
}

#[test]
fn a_histfile_set_in_zshrc_is_kept() {
    require_zsh!();
    let rc = format!("{DEFAULT_ZSHRC}HISTFILE=\"$HOME/mine\"\n");
    let mut s = Session::start_with(&[(".zshrc", &rc)], &[]);
    assert_eq!(s.histfile(), format!("{}/mine", s.home.display()));
}

#[test]
fn history_follows_a_zdotdir_set_in_zshenv() {
    require_zsh!();
    let mut s = Session::start_with(
        &[
            (".zshenv", "export ZDOTDIR=\"$HOME/.config/zsh\"\n"),
            (".config/zsh/.zshrc", DEFAULT_ZSHRC),
        ],
        &[],
    );
    let Some(expected) = s.plain_histfile() else {
        eprintln!("skipping: plain zsh sets no HISTFILE here");
        return;
    };
    assert_eq!(s.histfile(), expected);
}

#[test]
fn a_session_works_when_path_does_not_hold_termscribe() {
    require_zsh!();
    // The terminal starts the relay by its full path, and nothing in PATH leads to termscribe.
    let mut s = Session::start_with(&[], &[("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")]);
    s.run("echo no-path");
    assert_eq!(
        s.markdown(Selection::Last(1)),
        "```\n~ $ echo no-path\nno-path\n```\n"
    );
    // The `ts` function runs the binary the relay was started from.
    let shown = s.run("ts --stdout");
    assert!(shown.contains("$ echo no-path"), "{shown}");
}

#[test]
fn the_hooks_load_after_the_users_zshrc() {
    require_zsh!();
    // The user's alias exists before the hooks load, so the hooks leave the name `ts` alone.
    let rc = format!("{DEFAULT_ZSHRC}alias ts='echo user-ts'\n");
    let mut s = Session::start_with(&[(".zshrc", &rc)], &[]);
    let shown = s.run("ts");
    assert!(shown.contains("user-ts"), "{shown}");
    let shown = s.run("type ts");
    assert!(shown.contains("alias"), "{shown}");
}

#[test]
fn the_line_that_termscribe_0_1_0_added_to_zshrc_is_harmless_in_a_session() {
    require_zsh!();
    let rc = format!("{DEFAULT_ZSHRC}eval \"$(termscribe init zsh)\"\n");
    let mut s = Session::start_with(&[(".zshrc", &rc)], &[]);
    s.run("echo after-old-line");
    assert_eq!(
        s.markdown(Selection::Last(1)),
        "```\n~ $ echo after-old-line\nafter-old-line\n```\n"
    );
}

#[test]
fn the_shim_directory_is_removed_when_the_session_ends() {
    require_zsh!();
    let mut s = Session::start();
    let shim = s.socket.with_extension("zdot");
    assert!(
        shim.is_dir(),
        "{} should exist during the session",
        shim.display()
    );
    s.send(b"exit\n");
    let deadline = Instant::now() + WAIT;
    while shim.exists() {
        assert!(
            Instant::now() < deadline,
            "{} was never removed",
            shim.display()
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!s.socket.exists(), "the socket should be removed too");
}

#[test]
fn an_unsupported_shell_starts_plain_with_a_warning() {
    // `echo` stands in for a shell. The relay must not wrap it, and must say why.
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_termscribe"))
        .args(["relay", "--shell", "/bin/echo"])
        .env_remove("TERMSCRIBE_DISABLED")
        .output()
        .expect("run relay");
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("only zsh is supported"), "{stderr}");
}

#[test]
fn disabling_termscribe_starts_the_shell_without_a_relay() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_termscribe"))
        .args(["relay", "--shell", "/bin/echo"])
        .env("TERMSCRIBE_DISABLED", "1")
        .output()
        .expect("run relay");
    assert!(output.status.success());
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
}

#[test]
fn format_options_are_available_to_tests() {
    // Keeps the public API used by the tests honest.
    let _ = FormatOptions::default();
}

/// A stand-in for `ssh`: it runs the remote command on this machine, with its own home and
/// without the variables that a real connection would not carry over.
fn fake_ssh(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    let script = r#"#!/bin/sh
for last; do :; done
unset TERMSCRIBE_SOCKET TERMSCRIBE_NONCE TERMSCRIBE_BIN TERMSCRIBE_USER_ZDOTDIR ZDOTDIR
HOME=$FAKE_REMOTE_HOME
TMPDIR=$HOME/tmp
SHELL=${FAKE_REMOTE_SHELL:-/bin/zsh}
export HOME TMPDIR SHELL
cd "$HOME" || exit 1
exec ${FAKE_REMOTE_SH:-sh} -c "$last"
"#;
    std::fs::write(bin.join("ssh"), script).expect("write fake ssh");
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755))
        .expect("chmod");
    let remote = dir.join("remote");
    std::fs::create_dir_all(remote.join("tmp")).expect("remote dirs");
    std::fs::write(remote.join(".zshrc"), "PROMPT='REMOTE> '\nRPROMPT=\n").expect("remote zshrc");
    std::fs::write(
        remote.join(".bash_profile"),
        "export BASH_SILENCE_DEPRECATION_WARNING=1\nPS1='REMOTE> '\nHISTCONTROL=ignoreboth\n",
    )
    .expect("remote bash profile");
}

const REMOTE_PROMPT: &str = "REMOTE> ";

fn session_with_fake_ssh(dir: &Path) -> Session {
    fake_ssh(dir);
    start_with_fake_ssh(dir, &[])
}

/// A session where `ssh` is the stand-in. Only the user's `.zshrc` can put it first in PATH,
/// because macOS reorders PATH in a login shell.
fn start_with_fake_ssh(dir: &Path, extra_env: &[(&str, &str)]) -> Session {
    let zshrc = format!(
        "PROMPT='PROMPT> '\nRPROMPT=\nPATH={}:$PATH\n",
        dir.join("bin").display()
    );
    let remote = dir.join("remote").display().to_string();
    let mut env = vec![("FAKE_REMOTE_HOME", remote.as_str())];
    env.extend_from_slice(extra_env);
    Session::start_with(&[(".zshrc", &zshrc)], &env)
}

/// Connects with `termscribe ssh prod` and waits for the prompt on the other side.
fn connect(s: &mut Session) {
    let start = s.len();
    s.send(b"termscribe ssh prod\n");
    s.wait_for_text(REMOTE_PROMPT, start);
    thread::sleep(Duration::from_millis(50));
}

#[test]
fn commands_on_another_machine_are_recorded_one_by_one_with_the_host() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = session_with_fake_ssh(&dir);
    s.run("echo before");
    connect(&mut s);
    s.run_until("echo on the remote", REMOTE_PROMPT);
    s.run_until("mkdir sub && cd sub", REMOTE_PROMPT);
    s.run_until("false", REMOTE_PROMPT);
    s.run_until("echo )", REMOTE_PROMPT);
    s.run_until("exit", PROMPT);
    s.run("echo after");

    let markdown = s.markdown(Selection::All);
    let expected = [
        "$ echo before\nbefore\n",
        "$ termscribe ssh prod\n",
        "prod:~ $ echo on the remote\non the remote\n",
        "$ mkdir sub && cd sub\n",
        "~/sub $ false\n[exit 1]\n",
        "$ echo )\n",
        "$ exit\n",
        "~ $ echo after\nafter\n",
    ];
    let mut at = 0;
    for part in expected {
        let found = markdown[at..].find(part);
        assert!(
            found.is_some(),
            "missing {part:?} after byte {at} in:\n{markdown}"
        );
        at += found.unwrap() + part.len();
    }
    assert!(markdown.contains("parse error"), "{markdown}");
}

#[test]
fn the_shortcut_copies_while_connected() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = session_with_fake_ssh(&dir);
    s.run("echo local before");
    connect(&mut s);
    s.run_until("echo over there", REMOTE_PROMPT);
    s.send(COPY_TRIGGER);
    let copied = s.wait_for_clipboard();
    assert!(copied.contains("prod:~ $ echo over there"), "{copied}");
    // Only the remote session: not the connection command, and nothing from before it.
    assert!(!copied.contains("termscribe ssh"), "{copied}");
    assert!(!copied.contains("local before"), "{copied}");
    s.run_until("exit", PROMPT);

    // Back on this machine, a default transcript is everything since the boundary again.
    let markdown = s.markdown(Selection::SinceBoundary);
    assert!(markdown.contains("local before"), "{markdown}");
    assert!(markdown.contains("termscribe ssh prod"), "{markdown}");
    assert!(markdown.contains("echo over there"), "{markdown}");
}

#[test]
fn a_remote_prompt_is_announced_to_ghostty_so_cmd_k_reaches_the_shell() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    let mut s = start_with_fake_ssh(&dir, &[("GHOSTTY_RESOURCES_DIR", "/nonexistent")]);
    let start = s.len();
    s.send(b"termscribe ssh prod\n");
    let shown = s.wait_for_text(REMOTE_PROMPT, start);
    // The prompt starts after a prompt mark, which is what Ghostty needs to forward Cmd+K.
    let mark = shown.rfind("\x1b]133;A\x1b\\").expect("prompt mark");
    assert!(mark < shown.rfind(REMOTE_PROMPT).unwrap(), "{shown:?}");
    let start = s.len();
    s.send(b"echo hi\n");
    let shown = s.wait_for_text(REMOTE_PROMPT, start);
    assert!(shown.contains("\x1b]133;C\x1b\\"), "{shown:?}");
    assert!(shown.contains("\x1b]133;D;0\x1b\\"), "{shown:?}");
}

#[test]
fn no_prompt_marks_are_added_outside_ghostty() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = session_with_fake_ssh(&dir);
    connect(&mut s);
    s.run_until("echo hi", REMOTE_PROMPT);
    assert!(!s.text_from(0).contains("\x1b]133;"));
}

#[test]
fn clearing_the_screen_at_a_remote_prompt_starts_a_new_transcript() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = session_with_fake_ssh(&dir);
    connect(&mut s);
    s.run_until("echo old", REMOTE_PROMPT);
    let start = s.len();
    s.send(&[0x0c]);
    s.wait_for_text(REMOTE_PROMPT, start);
    thread::sleep(Duration::from_millis(50));
    s.run_until("echo new", REMOTE_PROMPT);
    let since = s.markdown(Selection::SinceBoundary);
    assert!(since.contains("echo new"), "{since}");
    assert!(!since.contains("echo old"), "{since}");
}

#[test]
fn output_that_looks_like_a_remote_mark_is_ignored() {
    require_zsh!();
    let mut s = Session::start();
    s.run(r"printf '\033]7733;ts;@wrong;evil;s;~;sneaky\007shown\n'");
    let markdown = s.markdown(Selection::All);
    assert!(!markdown.contains("evil:"), "{markdown}");
    assert!(markdown.contains("shown"), "{markdown}");
}

#[test]
fn the_remote_startup_files_are_removed_when_the_shell_ends() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = session_with_fake_ssh(&dir);
    connect(&mut s);
    let leftovers = |dir: &Path| {
        std::fs::read_dir(dir.join("remote/tmp"))
            .expect("tmp")
            .count()
    };
    assert_eq!(leftovers(&dir), 1, "no startup directory while connected");
    s.run_until("exit", PROMPT);
    assert_eq!(leftovers(&dir), 0, "startup directory left behind");
}

#[test]
fn a_machine_with_another_shell_still_gives_a_shell() {
    require_zsh!();
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    let mut s = start_with_fake_ssh(&dir, &[("FAKE_REMOTE_SHELL", "/bin/sh")]);
    let start = s.len();
    s.send(b"termscribe ssh prod\n");
    s.wait_for_text("it records zsh and bash", start);
    let start = s.len();
    s.send(b"echo still-$((1+1))\n");
    s.wait_for_text("still-2", start);
    s.send(b"exit\n");
    s.wait_for_text("PROMPT> ", start);
}

fn bash_available() -> bool {
    Path::new("/bin/bash").exists()
}

fn start_with_remote_bash(dir: &Path) -> Session {
    fake_ssh(dir);
    start_with_fake_ssh(dir, &[("FAKE_REMOTE_SHELL", "/bin/bash")])
}

#[test]
fn bash_on_another_machine_is_recorded_command_by_command() {
    require_zsh!();
    if !bash_available() {
        eprintln!("skipping: /bin/bash not found");
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = start_with_remote_bash(&dir);
    s.run("echo before");
    connect(&mut s);
    s.run_until("echo on the remote", REMOTE_PROMPT);
    s.run_until("mkdir sub && cd sub", REMOTE_PROMPT);
    s.run_until("false", REMOTE_PROMPT);
    s.run_until("echo again", REMOTE_PROMPT);
    s.run_until("echo again", REMOTE_PROMPT);
    s.run_until("echo a | cat", REMOTE_PROMPT);
    s.run_until(" echo secret", REMOTE_PROMPT);
    s.run_until("echo multi; echo line", REMOTE_PROMPT);
    s.run_until("exit", PROMPT);
    s.run("echo after");

    let markdown = s.markdown(Selection::All);
    let expected = [
        "$ echo before\nbefore\n",
        "$ termscribe ssh prod\n",
        "prod:~ $ echo on the remote\non the remote\n",
        "$ mkdir sub && cd sub\n",
        "~/sub $ false\n[exit 1]\n",
        "$ echo again\nagain\n",
        "$ echo again\nagain\n",
        "$ echo a | cat\na\n",
        "$ echo multi; echo line\nmulti\nline\n",
        "$ exit\n",
        "~ $ echo after\nafter\n",
    ];
    let mut at = 0;
    for part in expected {
        let found = markdown[at..].find(part);
        assert!(
            found.is_some(),
            "missing {part:?} after byte {at} in:\n{markdown}"
        );
        at += found.unwrap() + part.len();
    }
    assert!(!markdown.contains("secret"), "{markdown}");
}

/// Behaves like util-linux `su`: the environment survives, except with `-`, which clears it
/// apart from the variables `--whitelist-environment` names.
const FAKE_SU: &str = r#"#!/bin/sh
if [ "$1" = --help ]; then echo "  -w, --whitelist-environment <list>  do not reset these variables"; exit 0; fi
login=; keep=
for a; do
  case $a in -|-l|--login) login=1 ;; --whitelist-environment=*) keep=${a#*=} ;; esac
done
echo switching
if [ -n "$login" ]; then
  set -- TERM="$TERM" HOME="$HOME" PATH="$PATH"
  for n in $(echo "$keep" | tr , ' '); do
    eval "v=\${$n}"
    set -- "$@" "$n=$v"
  done
  exec env -i "$@" /bin/bash -i
fi
exec /bin/bash -i
"#;

/// A remote `su`: a program that starts a new interactive bash and keeps the environment, as
/// `su` does without `-`. The new shell reads the user's `~/.bashrc`.
fn fake_su(dir: &Path, bashrc: &str) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("remote/bin");
    std::fs::create_dir_all(&bin).expect("remote bin");
    std::fs::write(bin.join("su"), FAKE_SU).expect("su");
    std::fs::set_permissions(bin.join("su"), std::fs::Permissions::from_mode(0o755))
        .expect("chmod");
    std::fs::write(
        dir.join("remote/.bash_profile"),
        "export BASH_SILENCE_DEPRECATION_WARNING=1\nPS1='REMOTE> '\nPATH=$HOME/bin:$PATH\n",
    )
    .expect("profile");
    std::fs::write(dir.join("remote/.bashrc"), bashrc).expect("bashrc");
}

#[test]
fn commands_in_a_shell_started_by_su_are_recorded_one_by_one() {
    require_zsh!();
    if !bash_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    fake_su(
        &dir,
        "export BASH_SILENCE_DEPRECATION_WARNING=1\nPS1='NESTED> '\n",
    );
    let mut s = start_with_fake_ssh(&dir, &[("FAKE_REMOTE_SHELL", "/bin/bash")]);
    connect(&mut s);
    s.run_until("echo outer", REMOTE_PROMPT);
    s.run_until("su", "NESTED> ");
    s.run_until("echo inner", "NESTED> ");
    s.run_until("false", "NESTED> ");
    s.run_until("exit", REMOTE_PROMPT);
    s.run_until("echo outer again", REMOTE_PROMPT);
    s.run_until("exit", PROMPT);

    let markdown = s.markdown(Selection::All);
    let expected = [
        "prod:~ $ echo outer\nouter\n",
        "$ su\nswitching\n",
        "$ echo inner\ninner\n",
        "$ false\n[exit 1]\n",
        "$ exit\n",
        "$ echo outer again\nouter again\n",
    ];
    let mut at = 0;
    for part in expected {
        let found = markdown[at..].find(part);
        assert!(
            found.is_some(),
            "missing {part:?} after byte {at} in:\n{markdown}"
        );
        at += found.unwrap() + part.len();
    }
    assert!(!markdown.contains("_termscribe"), "{markdown}");
}

#[test]
fn commands_in_a_login_shell_started_by_su_are_recorded_one_by_one() {
    require_zsh!();
    if !bash_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    fake_su(
        &dir,
        "export BASH_SILENCE_DEPRECATION_WARNING=1\nPS1='NESTED> '\n",
    );
    let mut s = start_with_fake_ssh(&dir, &[("FAKE_REMOTE_SHELL", "/bin/bash")]);
    connect(&mut s);
    s.run_until("su -", "NESTED> ");
    s.run_until("echo inner", "NESTED> ");
    s.run_until("exit", REMOTE_PROMPT);
    s.run_until("echo outer again", REMOTE_PROMPT);
    s.run_until("exit", PROMPT);
    let markdown = s.markdown(Selection::All);
    for part in [
        "$ su -\nswitching\n",
        "$ echo inner\ninner\n",
        "$ echo outer again\nouter again\n",
    ] {
        assert!(markdown.contains(part), "missing {part:?} in:\n{markdown}");
    }
}

#[test]
fn a_shell_started_by_su_keeps_its_own_prompt_command() {
    require_zsh!();
    if !bash_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    fake_su(
        &dir,
        "PS1='NESTED> '\nPROMPT_COMMAND=\"$PROMPT_COMMAND; echo nested-hook\"\n",
    );
    let mut s = start_with_fake_ssh(&dir, &[("FAKE_REMOTE_SHELL", "/bin/bash")]);
    connect(&mut s);
    s.run_until("su", "NESTED> ");
    let shown = s.run_until("echo first", "NESTED> ");
    assert!(shown.contains("nested-hook"), "{shown:?}");
    s.run_until("echo second", "NESTED> ");
    s.run_until("exit", REMOTE_PROMPT);
    s.run_until("exit", PROMPT);
    let markdown = s.markdown(Selection::All);
    // The first command stays inside `su`, and the ones after it are recorded on their own.
    assert!(markdown.contains("$ su\nswitching\n"), "{markdown}");
    assert!(markdown.contains("echo first"), "{markdown}");
    assert!(markdown.contains("$ echo second\nsecond\n"), "{markdown}");
    assert!(!markdown.contains("$ echo nested-hook"), "{markdown}");
}

#[test]
fn the_remote_bash_startup_files_are_removed_when_the_shell_ends() {
    require_zsh!();
    if !bash_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    let mut s = start_with_remote_bash(&dir);
    connect(&mut s);
    let leftovers = |dir: &Path| {
        std::fs::read_dir(dir.join("remote/tmp"))
            .expect("tmp")
            .count()
    };
    assert_eq!(leftovers(&dir), 1);
    s.run_until("exit", PROMPT);
    assert_eq!(leftovers(&dir), 0, "startup directory left behind");
}

#[test]
fn remote_bash_keeps_the_users_prompt_command_and_status() {
    require_zsh!();
    if !bash_available() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    std::fs::write(
        dir.join("remote/.bash_profile"),
        "PS1='REMOTE> '\nPROMPT_COMMAND='echo user-hook-ran'\n",
    )
    .expect("profile");
    let mut s = start_with_fake_ssh(&dir, &[("FAKE_REMOTE_SHELL", "/bin/bash")]);
    connect(&mut s);
    let shown = s.run_until("false", REMOTE_PROMPT);
    assert!(shown.contains("user-hook-ran"), "{shown:?}");
    s.run_until("exit", PROMPT);
    let markdown = s.markdown(Selection::All);
    assert!(markdown.contains("$ false\n[exit 1]"), "{markdown}");
}

#[test]
fn the_remote_launcher_runs_under_dash() {
    require_zsh!();
    if !Path::new("/bin/dash").exists() || !bash_available() {
        eprintln!("skipping: /bin/dash or /bin/bash not found");
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let dir = dir.path().canonicalize().expect("canonical");
    fake_ssh(&dir);
    let mut s = start_with_fake_ssh(
        &dir,
        &[
            ("FAKE_REMOTE_SHELL", "/bin/bash"),
            ("FAKE_REMOTE_SH", "/bin/dash"),
        ],
    );
    connect(&mut s);
    s.run_until("echo under dash", REMOTE_PROMPT);
    s.run_until("exit", PROMPT);
    let markdown = s.markdown(Selection::All);
    assert!(
        markdown.contains("prod:~ $ echo under dash\nunder dash"),
        "{markdown}"
    );
}
