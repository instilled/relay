use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use rl::{cmd, hook};
use rl_core::Home;
use std::path::PathBuf;

/// Relay: list, attach and run shells for any agent. With no command, the
/// list.
/// `rl --version`: the crate's version and the commit it was built from
/// (`build.rs`), for bug reports.
const VERSION: &str = env!("RL_VERSION");

#[derive(Parser)]
#[command(name = "rl", version = VERSION)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start a session and print its name.
    New {
        /// A harness profile (claude, codex, ...); the arguments after `--` go to it.
        #[arg(long)]
        harness: Option<String>,
        /// Where it runs (default: here).
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Its name on the list, and in its harness where that takes one.
        #[arg(long)]
        name: Option<String>,
        /// File it under this topic (one word).
        #[arg(long)]
        topic: Option<String>,
        /// Start it in its harness's own background (claude, codex), not
        /// held by Relay; the arguments after `--` are its first prompt.
        #[arg(long)]
        bg: bool,
        /// Print the name only.
        #[arg(long)]
        name_only: bool,
        /// The command to run; empty starts a shell.
        #[arg(last = true)]
        argv: Vec<String>,
    },
    /// List sessions.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Attach this terminal to a session (ctrl+\ detaches).
    Attach { name: String },
    /// Close a running session.
    Stop { name: String },
    /// Remove a session that is not running.
    Rm { name: String },
    /// Set your own colour for a session in the list: a name (red, blue,
    /// green, yellow, purple, orange, pink, cyan), `#rrggbb`, or `none`.
    /// The session is a held one's name, or a row's key as the list shows it
    /// (`n:claude:<id>`, `o:claude:<session id>`).
    Color { session: String, colour: String },
    /// Serve send, who and inbox to an agent over stdio (an MCP server).
    Mcp {
        /// The harness that runs it (what `rl setup` registered it with).
        #[arg(long)]
        harness: String,
    },
    /// Install the hooks and register the MCP server with each harness. On
    /// a terminal, a walk through it; `--yes`, or no terminal, plain output.
    Setup {
        /// Take Relay's hooks and server out again.
        #[arg(long, conflicts_with = "check")]
        remove: bool,
        /// Change nothing: say what a run would change, one line per
        /// harness, and exit 1 when anything needs setting up.
        #[arg(long)]
        check: bool,
        /// Only this harness (repeatable); default: each one found on PATH.
        #[arg(long = "harness", value_name = "H")]
        harness: Vec<String>,
        /// Set up everything (but what you declined) without asking, and
        /// say what changed as plain lines.
        #[arg(long, conflicts_with_all = ["check", "remove"])]
        yes: bool,
    },
    /// Report a bug in Relay, or a harness that changed under it, as an
    /// issue on Relay's GitHub repository: each is shown first, and posted
    /// only on your yes. On a terminal, a screen: `tab` between the bug and
    /// each harness change.
    Report {
        /// What went wrong: the bug's title.
        #[arg(conflicts_with = "dismiss")]
        words: Vec<String>,
        /// Show the issues; post nothing, ask nothing.
        #[arg(long)]
        dry_run: bool,
        /// Dismiss the harness changes there are to report, posting nothing.
        #[arg(long, conflicts_with = "dry_run")]
        dismiss: bool,
        /// Leave out what `rl doctor` says (on the screen: ticked off).
        #[arg(long)]
        no_doctor: bool,
    },
    /// A topic that one session coordinates.
    #[command(subcommand)]
    Topic(Topic),
    /// The harnesses found, their versions, and what drift Relay noticed.
    Doctor,
    /// Install the latest release now (a release install; a build from a
    /// checkout updates with git pull and scripts/install).
    Update {
        /// Only say whether a newer release is out.
        #[arg(long)]
        check: bool,
    },
    /// The editor a harness's `ctrl+g` starts on its prompt: its last reply
    /// in the reader, the notes on it put in the prompt; any other file in
    /// your own editor, with every argument as it came (`+12 file`, `-x`).
    Edit {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<std::ffi::OsString>,
    },
}

fn topic(home: &rl_core::Home, t: Topic) -> anyhow::Result<()> {
    use rl::coordinate as c;
    let said = match t {
        Topic::Coordinate { topic, session } => c::coordinate(home, &topic, &session)?,
        Topic::Status { topic } => c::status(home, &topic)?,
        Topic::Limit { topic, workers } => c::limit(home, &topic, workers)?,
        Topic::Pause { topic } => c::pause(home, &topic, true)?,
        Topic::Resume { topic } => c::pause(home, &topic, false)?,
        Topic::End { topic } => c::end(home, &topic)?,
        Topic::Settle { slug } => return rl::settle::run(home, &slug),
    };
    println!("{said}");
    Ok(())
}

#[derive(Subcommand)]
enum Topic {
    /// Make a session the topic's coordinator: it starts the others, hears
    /// of each one's turns, and steers them. Its job is mailed to it.
    Coordinate {
        topic: String,
        /// Its address (`rl ls`): a held session's name, or its id.
        session: String,
    },
    /// Who is in the topic, how each stands, and what is queued.
    Status { topic: String },
    /// How many of its workers may be open at once (6 to begin with).
    Limit { topic: String, workers: usize },
    /// Start nothing more, and do not wake the coordinator. Running sessions
    /// go on.
    Pause { topic: String },
    /// Undo `pause`: what happened meanwhile is told now.
    Resume { topic: String },
    /// Take the coordinator, its brief, memory and log away. No session is
    /// stopped.
    End { topic: String },
    /// Deals with what the topic's sessions told (run by Relay itself).
    #[command(hide = true)]
    Settle { slug: String },
}

fn main() {
    rl::trace::born();
    // Before any thread: where this build is, kept for a new one put there
    // (`rebuilt`), and what an older one carried on with, out of the
    // environment.
    let _ = rl_core::own_exe();
    rl::rebuilt::take_env();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build();
    match runtime {
        Ok(rt) => rt.block_on(start()),
        Err(e) => {
            eprintln!("rl: {e}");
            std::process::exit(1);
        }
    }
}

async fn start() {
    // `rl hook` is read before clap reads anything: a hook never fails the
    // agent that called it, nor prints.
    if let Some(words) = hook::args() {
        if let (Some(words), Ok(home)) = (hook::words(&words), Home::resolve()) {
            let code = hook::hook(&home, &words).await;
            home.close_if_there();
            if code != 0 {
                std::process::exit(code);
            }
        }
        return;
    }
    if let Err(e) = run(Cli::parse()).await {
        eprintln!("rl: {e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let home = Home::resolve()?;
    // The home and what it keeps are the user's alone, made so before
    // anything is written there.
    home.ensure_store()
        .with_context(|| format!("making {} private", home.path().display()))?;
    rl::trace::open(&home);
    rl::drift::install(&home);
    let Some(command) = cli.command else {
        use std::io::IsTerminal;
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            anyhow::bail!("the list needs a terminal · rl ls lists sessions as text");
        }
        // The first start walks through setup once; never inside a held
        // session. `ctrl+c` there leaves without the list.
        if rl::setup::should_ask(&home, true, std::env::var_os("RL_SESSION").is_some()) {
            match rl::tui::wizard::first_run(&home) {
                Ok(rl::tui::wizard::model::Ended::Interrupted) => return Ok(()),
                Ok(_) => {}
                Err(e) => eprintln!("rl setup: {e:#}"),
            }
        }
        return rl::tui::run(&home).await;
    };
    match command {
        Command::New {
            harness,
            cwd,
            name,
            topic,
            bg,
            name_only,
            argv,
        } => {
            let new = cmd::New {
                harness,
                cwd,
                name,
                topic,
                bg,
                name_only,
                argv,
            };
            cmd::new(&home, new).await
        }
        Command::Ls { json } => cmd::ls(&home, json),
        Command::Attach { name } => cmd::attach(&home, &name).await,
        Command::Stop { name } => cmd::stop(&home, &name).await,
        Command::Rm { name } => cmd::rm(&home, &name).await,
        Command::Color { session, colour } => {
            println!("{}", cmd::color(&home, &session, &colour)?);
            Ok(())
        }
        Command::Setup {
            check: true, harness, ..
        } => {
            if rl::setup::main_check(&home, &harness)? {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Setup {
            remove, harness, yes, ..
        } => {
            use std::io::IsTerminal;
            let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            let in_session = std::env::var_os("RL_SESSION").is_some();
            if !remove && !yes && harness.is_empty() && terminal && !in_session {
                return rl::tui::wizard::command(&home);
            }
            rl::setup::main(&home, &harness, remove)
        }
        Command::Report { dismiss: true, .. } => {
            let n = rl::drift::dismiss(&rl::drift::dir(&home))?;
            println!("dismissed {n}");
            Ok(())
        }
        Command::Report {
            words,
            dry_run,
            no_doctor,
            ..
        } => {
            use std::io::IsTerminal;
            let words = words.join(" ");
            let bug = (!words.trim().is_empty()).then_some(words);
            let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
            let in_session = std::env::var_os("RL_SESSION").is_some();
            if terminal && !dry_run && !in_session {
                return rl::tui::report::command(&home, bug, !no_doctor);
            }
            let ask = rl::report::Ask {
                bug,
                doctor: !no_doctor,
                dry_run,
            };
            let stdin = std::io::stdin();
            rl::report::plain(&home, &ask, &mut stdin.lock(), &mut std::io::stdout())
        }
        // The harnesses it asks and tells block.
        Command::Topic(t) => tokio::task::spawn_blocking(move || topic(&home, t)).await?,
        Command::Doctor => rl::drift::doctor(&home, &mut std::io::stdout()),
        Command::Update { check } => rl::update::command(&home, check, &mut std::io::stdout()),
        // Exits as your own editor does, where it is that.
        Command::Edit { args } => rl::annotate::edit(&home, &args).await,
        // Blocks on stdin; the harnesses it asks block too.
        Command::Mcp { harness } => tokio::task::spawn_blocking(move || rl::mcp::run(&home, &harness)).await?,
    }
}
