use anyhow::{Context, Result, anyhow, bail};
use blueberry::{
    completion, config,
    engine::CommandIndex,
    host,
    model::Completion,
    probe,
    ranking::Learning,
    sources,
    spec_catalog::{Catalog, CatalogLoadError, CheckReport, SpecDiagnostic},
};
use clap::{Parser, Subcommand};
use std::{
    collections::BTreeMap,
    env,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Parser)]
#[command(version, about = "Blueberry · 离线终端补全和中文命令向导")]
struct Cli {
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// 仅用手动提供的报错生成本地建议。不会执行命令。
    Fix {
        #[arg(long, value_enum, default_value = "pwsh")]
        shell: blueberry_cli::Shell,
        #[arg(long)]
        line: String,
        #[arg(long, default_value = "")]
        error: String,
        #[arg(long)]
        json: bool,
    },
    /// 离线解释当前命令。cursor 按 UTF-8 字节计。
    Inspect {
        #[arg(long, value_enum, default_value = "pwsh")]
        shell: blueberry_cli::Shell,
        #[arg(long)]
        line: String,
        #[arg(long)]
        cursor: Option<usize>,
        #[arg(long, default_value = ".")]
        cwd: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Print session-scoped native completions. Does not change startup files.
    Init {
        #[arg(long, value_enum)]
        shell: blueberry_cli::Shell,
    },
    /// 中文命令向导。离线填写参数并预览，永不自动执行。
    Guide(blueberry_cli::Guide),
    /// 显式检查、备份并迁移配置，或恢复上次迁移。
    Migrate(blueberry_cli::Migration),
    /// 查询主动开启的本地命令历史，默认仅显示当前项目。
    History(blueberry_cli::History),
    /// Upgrade a managed installation (waits for active sessions to exit).
    #[command(alias = "update")]
    Upgrade(blueberry::maintenance::Upgrade),
    /// Restore the previous complete managed installation.
    Rollback,
    /// Remove the managed installation while preserving user data.
    Uninstall,
    /// Inspect or cancel a queued installation operation.
    Maintenance {
        #[command(subcommand)]
        command: blueberry::maintenance::Maintenance,
    },
    /// Paired plain PowerShell vs complete product startup, with the same profiles.
    #[cfg(windows)]
    ProductProbe {
        /// PowerShell executable. Auto-detected when omitted.
        #[arg(long)]
        shell: Option<PathBuf>,
        #[arg(long,default_value_t=10,value_parser=clap::value_parser!(u16).range(1..1001))]
        iterations: u16,
        #[arg(long, value_enum, default_value = "direct")]
        host_mode: host::HostMode,
        #[arg(long)]
        host_executable: Option<PathBuf>,
        /// Launch a prepared isolated PowerShell profile entry instead of the EXE.
        #[arg(long)]
        profile_entry: bool,
        /// Prepared profile identity outside PSHOME (for disposable CI accounts).
        #[arg(long, requires = "profile_entry")]
        profile_fixture: Option<PathBuf>,
        /// Keep ambient caches, or isolate cold/warm LOCALAPPDATA for each pair.
        #[arg(long, value_enum, default_value = "ambient")]
        cache_state: blueberry::product_probe::CacheState,
        /// Diagnostic only: writes numeric candidate traces, invalid for acceptance.
        #[arg(long)]
        diagnostic_trace_directory: Option<PathBuf>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Diagnose visible input latency across plain, nested and complete hosts.
    #[cfg(windows)]
    LayerProbe {
        /// PowerShell executable. Auto-detected when omitted.
        #[arg(long)]
        shell: Option<PathBuf>,
        #[arg(long, default_value_t = 30, value_parser=clap::value_parser!(u16).range(1..1001))]
        samples: u16,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Internal minimal ConPTY forwarder used by layer-probe.
    #[cfg(windows)]
    #[command(hide = true)]
    LayerPassthrough {
        #[arg(long)]
        shell: PathBuf,
    },
    /// Internal direct-console pipe experiment used by layer-probe.
    #[cfg(windows)]
    #[command(hide = true)]
    LayerDirectService {
        #[arg(long)]
        shell: PathBuf,
        #[arg(long)]
        report: PathBuf,
    },
    /// Measure six complete-host scenarios with profile and explicit cache states.
    BetaProbe {
        /// PowerShell executable. Auto-detected when omitted.
        #[arg(long)]
        shell: Option<PathBuf>,
        #[arg(long, default_value_t = 300, value_parser=clap::value_parser!(u16).range(1..10001))]
        samples: u16,
        #[arg(long, value_enum, default_value = "osc")]
        transport: host::Transport,
        #[arg(long, value_enum, default_value = "nested")]
        host_mode: host::HostMode,
        #[arg(long)]
        no_descriptions: bool,
        #[arg(long)]
        host_executable: Option<PathBuf>,
        /// Diagnostic only: numeric traces invalidate acceptance timing.
        #[arg(long)]
        diagnostic_trace_directory: Option<PathBuf>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Start a shell in an isolated completion session.
    Run {
        #[arg(long, value_enum)]
        integration: Option<blueberry::adapters::Integration>,
        /// Shell 名称或路径。省略时，Windows 自动查找 PowerShell，Unix 优先使用受支持的 $SHELL。
        #[arg(long)]
        shell: Option<PathBuf>,
        #[arg(long)]
        no_profile: bool,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Write numeric performance events to a new JSONL file (no input text).
        #[arg(long)]
        trace: Option<PathBuf>,
        /// Transport for the selected host (direct requires pipe).
        #[arg(long, value_enum)]
        transport: Option<host::Transport>,
        /// Windows defaults to direct (pipe); nested provides ConPTY compatibility.
        #[arg(long, value_enum)]
        host_mode: Option<host::HostMode>,
        /// Select a session-private PSReadLine baseline (direct host only).
        #[arg(long, value_enum)]
        psreadline_version: Option<host::PsReadLineVersion>,
    },
    /// Complete an input line without starting PowerShell (cursor is a UTF-8 byte offset).
    Complete {
        #[arg(
            long,
            required_unless_present = "stdin",
            conflicts_with = "stdin",
            allow_hyphen_values = true
        )]
        line: Option<String>,
        /// Read the buffer from standard input so it stays out of process arguments.
        #[arg(long)]
        stdin: bool,
        #[arg(long, value_enum, default_value = "pwsh")]
        shell: blueberry_cli::Shell,
        /// Emit just the insertion strings, one suggestion per line.
        #[arg(long,conflicts_with_all=["json","explain"])]
        words: bool,
        #[arg(long)]
        cursor: Option<usize>,
        #[arg(long)]
        cwd: Option<PathBuf>,
        #[arg(long)]
        json: bool,
        /// Explain the parsed context, selected specification, data sources,
        /// and why each returned candidate was included.
        #[arg(long)]
        explain: bool,
    },
    /// Check and inspect declarative TOML completion specifications.
    Specs {
        #[command(subcommand)]
        command: SpecsCommand,
    },
    /// Create or validate a TOML theme and behavior file.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Print the current theme using sample candidates.
    Theme,
    /// Manage the optional enhanced Windows Terminal component.
    Terminal {
        #[arg(value_enum)]
        action: blueberry::terminal_component::Action,
        #[arg(long)]
        package: Option<PathBuf>,
        #[arg(long)]
        install_root: Option<PathBuf>,
    },
    /// Print or manage the dedicated Windows Terminal JSON fragment.
    TerminalProfile {
        #[arg(long)]
        shell: Option<PathBuf>,
        #[arg(long, conflicts_with_all = ["status", "remove"])]
        install: bool,
        #[arg(long, conflicts_with = "remove")]
        status: bool,
        #[arg(long)]
        remove: bool,
    },
    /// Print runtime and configuration diagnostics.
    Doctor {
        #[arg(long, value_enum)]
        shell: Option<blueberry_cli::Shell>,
        #[arg(long)]
        json: bool,
    },
    /// Inspect installed tools, specifications and learned help.
    Tools {
        #[arg(long)]
        json: bool,
    },
    /// Open the first-use guide and choose basic defaults.
    Setup,
    /// Open favorites, templates and PSReadLine history.
    Hub {
        #[arg(long)]
        query: Option<String>,
        #[arg(long, requires = "command", conflicts_with = "remove")]
        add: Option<String>,
        #[arg(long, requires = "add", conflicts_with = "remove")]
        command: Option<String>,
        #[arg(long, conflicts_with_all = ["add", "command"])]
        remove: Option<String>,
    },
    /// Review and approve declarative commands supplied by the current Git repository.
    Packs {
        #[command(subcommand)]
        command: PacksCommand,
    },
    #[cfg(windows)]
    #[command(hide = true)]
    ProfileService {
        pid: u32,
        shell: PathBuf,
        #[arg(value_enum)]
        editor: host::PsReadLineVersion,
    },
    /// Prepare standalone PowerShell files or manage profile startup hooks.
    Startup {
        #[arg(value_enum)]
        action: StartupAction,
        /// Operate on an explicit profile (useful for isolated environments).
        #[arg(long)]
        profile: Option<PathBuf>,
        #[arg(long, hide = true)]
        owned_only: bool,
    },
    /// Manage local, hashed candidate selection statistics.
    Learning {
        #[command(subcommand)]
        command: LearningCommand,
    },
    /// Exercise the real PowerShell adapter over ConPTY and report timings.
    Probe {
        /// PowerShell executable. Auto-detected when omitted.
        #[arg(long)]
        shell: Option<PathBuf>,
        #[arg(long,default_value_t=3,value_parser=clap::value_parser!(u16).range(1..101))]
        iterations: u16,
        #[arg(long)]
        with_profile: bool,
        #[arg(long, conflicts_with = "with_profile")]
        host: bool,
        #[arg(long, requires = "host")]
        no_descriptions: bool,
        /// Measure a frozen host release with this probe harness.
        #[arg(long, requires = "host")]
        host_executable: Option<PathBuf>,
        /// Diagnostic run only: enable host traces in this directory.
        #[arg(long, requires = "host")]
        trace_dir: Option<PathBuf>,
        /// Compare a frozen adapter script using the current measurement harness.
        #[arg(long, conflicts_with = "host")]
        adapter_script: Option<PathBuf>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

#[derive(Clone, clap::ValueEnum)]
enum StartupAction {
    /// Prepare standalone editor DLLs in the temporary cache without enabling a profile.
    #[cfg(windows)]
    Prepare,
    #[cfg(windows)]
    #[value(hide = true)]
    StagePackage,
    #[value(hide = true)]
    PrepareRollback,
    Enable,
    Disable,
    Status,
}
#[derive(Subcommand)]
enum PacksCommand {
    List,
    Review,
    Approve { digest: String },
    Revoke,
}

#[derive(Subcommand)]
enum SpecsCommand {
    /// Search optional offline and installed packages.
    Search {
        #[arg(default_value = "")]
        query: String,
    },
    /// Display source, version, schema and SHA-256.
    Info {
        name: String,
    },
    /// Install a bundled package, local file or SHA-256 pinned HTTPS document.
    Add {
        source: String,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Refresh bundled packages offline or supply a new source explicitly.
    Update {
        name: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        sha256: Option<String>,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Rollback {
        name: String,
    },
    Remove {
        name: String,
    },
    /// Browse and manage optional packages in the terminal.
    Manage,
    /// 创建带夹具的最小 TOML 规格，不覆盖现有文件。
    Init {
        name: String,
    },
    /// 在内置目录的副本中校验单个规格。
    Validate {
        file: PathBuf,
    },
    /// 在临时目录中验证规格的补全样例。
    Test {
        file: PathBuf,
    },
    /// Install a local declarative TOML specification after validating the combined catalog.
    Install {
        file: PathBuf,
    },
    /// Learn this installed executable's help into the local cache.
    Learn {
        command: String,
        #[arg(long)]
        context: Vec<String>,
    },
    /// Forget cached help for a command.
    Forget {
        command: String,
    },
    /// Validate every user specification in the configured directory.
    Check {
        /// Read specifications from this directory instead of the configured path.
        #[arg(long, alias = "dir")]
        directory: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// List effective built-in and user specification contexts.
    List {
        /// Read specifications from this directory instead of the configured path.
        #[arg(long, alias = "dir")]
        directory: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum LearningCommand {
    /// Remove all local selection statistics and start with a new salt.
    Clear,
}
#[derive(Subcommand)]
enum ConfigCommand {
    /// Open the Chinese interactive settings page.
    Edit,
    Init {
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Check,
}

struct CompletionRun {
    completion: Completion,
    request: sources::SourceRequest,
    catalog: std::borrow::Cow<'static, Catalog>,
    catalog_path: PathBuf,
    source_diagnostics: Vec<String>,
    project_incomplete: bool,
    paths_incomplete: bool,
    active_help: Vec<serde_json::Value>,
}

fn validate_cursor(line: &str, cursor: usize) -> Result<()> {
    if cursor > line.len() {
        bail!(
            "cursor must be within the UTF-8 line ({} > {})",
            cursor,
            line.len()
        );
    }
    if !line.is_char_boundary(cursor) {
        bail!("cursor must point to a UTF-8 character boundary");
    }
    Ok(())
}

fn load_catalog(directory: &Path) -> Result<Catalog> {
    Catalog::load_user_dir(directory).map_err(|error| match error {
        CatalogLoadError::Io { path, source } => {
            anyhow!("无法读取用户规格目录 {}: {source}", path.display())
        }
    })
}

fn catalog_directory(settings: &config::Config, config_path: Option<&Path>) -> PathBuf {
    completion::catalog_path(settings, config_path)
}

fn complete_line(
    settings: &config::Config,
    config_path: Option<&Path>,
    line: &str,
    cursor: usize,
    cwd: &Path,
    shell: blueberry_cli::Shell,
    adapter: bool,
) -> Result<CompletionRun> {
    let catalog_path = catalog_directory(settings, config_path);
    let mut catalog = if catalog_path.try_exists()? {
        std::borrow::Cow::Owned(load_catalog(&catalog_path)?)
    } else {
        std::borrow::Cow::Borrowed(Catalog::builtin())
    };
    let posix = !shell.powershell() && shell != blueberry_cli::Shell::Cmd;
    let context = if posix {
        blueberry_parser::posix::context(line, cursor)
    } else {
        CommandIndex::default().input_context(line, cursor)
    };
    let index =
        if !context.command_position && (adapter || !blueberry::knowledge::cache_dir().is_dir()) {
            CommandIndex::default()
        } else {
            CommandIndex::discover()
        };
    let command = if context.command_position {
        &context.prefix
    } else {
        &context.command
    };
    let mut active_help = Vec::new();
    if let Some(entry) = index
        .executable(command)
        .and_then(|p| blueberry::knowledge::entry(command, &p, cwd))
    {
        let records = blueberry::knowledge::records(&blueberry::knowledge::cache_dir());
        for record in records.iter().filter(|r| {
            r.entry.fingerprint == entry.fingerprint && blueberry::knowledge::current(r)
        }) {
            active_help.push(serde_json::json!({
                "command": record.entry.command,
                "context": record.context,
                "adapter": record.page.adapter,
                "commands_complete": record.page.commands_complete,
                "options_complete": record.page.options_complete,
                "truncated": record.page.truncated,
                "source": record.entry.path,
            }));
            catalog.to_mut().apply_help(record);
        }
    }
    let environment = Arc::new(env::vars().collect::<BTreeMap<_, _>>());
    let (mut base, mut request) = completion::plan_for_shell(
        &index,
        &catalog,
        line,
        cursor,
        cwd,
        Some(&context),
        1,
        environment,
        settings.completion.fuzzy,
        settings.completion.dynamic,
        &settings.descriptions,
        shell,
    );
    completion::apply_dialect(shell, &mut base, &mut request);
    let updates = sources::collect_once(&request);
    let project_incomplete = updates[0].incomplete;
    let paths_incomplete = updates[1].incomplete;
    let source_diagnostics = updates
        .iter()
        .flat_map(|update| update.diagnostics.iter().cloned())
        .collect::<Vec<_>>();
    let usage = settings
        .learning
        .enabled
        .then(|| blueberry::ranking::UsageSnapshot::load(&config::statistics_path()));
    let mut completion = completion::merge(
        base,
        &request,
        [Some(&updates[0]), Some(&updates[1])],
        usage.as_ref(),
        settings.completion.max_results,
        &settings.descriptions,
    );
    if settings.english(command) {
        for row in &mut completion.candidates {
            blueberry::locale::localize(row);
        }
    }
    Ok(CompletionRun {
        completion,
        request,
        catalog,
        catalog_path,
        source_diagnostics,
        project_incomplete,
        paths_incomplete,
        active_help,
    })
}

fn diagnostic_json(diagnostic: &SpecDiagnostic) -> serde_json::Value {
    serde_json::json!({
        "source": diagnostic.source,
        "path": diagnostic.path,
        "severity": diagnostic.severity.to_string(),
        "message": diagnostic.message,
        "context": diagnostic.context,
    })
}

fn source_reason(source: &str) -> (&'static str, &'static str) {
    match source {
        "" => ("command or shell snapshot match", "命令或会话快照匹配"),
        "blueberry:offline" => ("offline supplement", "离线补充规格"),
        "本地路径" => ("local path match", "本地路径匹配"),
        s if s.starts_with("fig@") => ("offline Fig specification match", "离线 Fig 规格匹配"),
        s if s.starts_with("builtin") => ("built-in specification match", "内置规格匹配"),
        _ => ("user or dynamic source match", "用户规格或动态数据源匹配"),
    }
}

fn print_completion_explanation(run: &CompletionRun, json: bool) -> Result<()> {
    let request = &run.request;
    let diagnostics = run
        .catalog
        .diagnostics()
        .iter()
        .map(diagnostic_json)
        .collect::<Vec<_>>();
    if json {
        let candidates = run
            .completion
            .candidates
            .iter()
            .map(|candidate| {
                serde_json::json!({
                    "label": candidate.label,
                    "kind": format!("{:?}", candidate.kind),
                    "source": if candidate.source.is_empty() { "engine" } else { candidate.source.as_str() },
                    "detail": candidate.detail,
                    "reason": source_reason(&candidate.source).0,
                    "match_reason": candidate.match_reason,
                    "description_source": candidate.description_source,
                    "language": candidate.language,
                })
            })
            .collect::<Vec<_>>();
        let payload = serde_json::json!({
            "completion": &run.completion,
            "explain": {
                "context": {
                    "command": request.context.command,
                    "arguments": request.context.arguments,
                    "prefix": request.context.prefix,
                    "replace_start": request.context.replace_start,
                    "replace_end": request.context.replace_end,
                    "command_position": request.context.command_position,
                    "suppressed": request.context.suppressed,
                },
                "catalog": {
                    "directory": run.catalog_path,
                    "diagnostics": diagnostics,
                    "learned_help": run.active_help,
                },
                "sources": {
                    "project_requested": request.project,
                    "paths_requested": request.paths,
                    "provider": request.provider,
                    "project_incomplete": run.project_incomplete,
                    "paths_incomplete": run.paths_incomplete,
                    "diagnostics": run.source_diagnostics,
                },
                "matching": {
                    "fuzzy": request.fuzzy,
                    "candidate_count": candidates.len(),
                    "candidates": candidates,
                },
            },
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("补全解释");
    println!(
        "上下文: command={}  prefix={:?}  替换范围={}..{}  command_position={}  suppressed={}",
        request.context.command,
        request.context.prefix,
        request.context.replace_start,
        request.context.replace_end,
        request.context.command_position,
        request.context.suppressed
    );
    println!(
        "规格目录: {}  规格诊断: {} 条",
        run.catalog_path.display(),
        diagnostics.len()
    );
    for help in &run.active_help {
        println!(
            "  本机帮助: {} {} · adapter={} · commands_complete={} · options_complete={}",
            help["command"],
            help["context"],
            help["adapter"],
            help["commands_complete"],
            help["options_complete"]
        );
    }
    println!(
        "数据源: project={} paths={} provider={} incomplete={} (project={}, paths={})",
        request.project,
        request.paths,
        request.provider.as_deref().unwrap_or("无"),
        run.completion.incomplete,
        run.project_incomplete,
        run.paths_incomplete
    );
    for diagnostic in run.catalog.diagnostics() {
        println!(
            "  [{}] {}: {}",
            diagnostic.severity, diagnostic.path, diagnostic.message
        );
    }
    for diagnostic in &run.source_diagnostics {
        println!("  [source] {diagnostic}");
    }
    if run.completion.candidates.is_empty() {
        println!("候选: 0（没有通过当前上下文和匹配规则的候选）");
    } else {
        println!("候选: {} 条", run.completion.candidates.len());
        for candidate in &run.completion.candidates {
            let source = if candidate.source.is_empty() {
                "engine"
            } else {
                candidate.source.as_str()
            };
            let reason = source_reason(&candidate.source).1;
            println!(
                "  {}\t{:?}\tsource={}\t{}",
                candidate.label, candidate.kind, source, reason
            );
        }
    }
    Ok(())
}

fn empty_check_report() -> CheckReport {
    CheckReport {
        files: Vec::new(),
        diagnostics: Vec::new(),
    }
}

fn check_catalog_directory(directory: &Path, explicit: bool) -> Result<CheckReport> {
    match Catalog::check_dir(directory) {
        Ok(report) => Ok(report),
        Err(CatalogLoadError::Io { source, .. })
            if !explicit && source.kind() == std::io::ErrorKind::NotFound =>
        {
            Ok(empty_check_report())
        }
        Err(error) => Err(load_catalog_error(error)),
    }
}

fn load_catalog_error(error: CatalogLoadError) -> anyhow::Error {
    match error {
        CatalogLoadError::Io { path, source } => {
            anyhow!("无法读取用户规格目录 {}: {source}", path.display())
        }
    }
}

fn print_check_report(directory: &Path, report: &CheckReport, json: bool) -> Result<()> {
    if json {
        let files = report
            .files
            .iter()
            .map(|file| {
                serde_json::json!({
                    "path": file.path,
                    "valid": file.valid,
                    "node_count": file.node_count,
                    "option_set_count": file.option_set_count,
                })
            })
            .collect::<Vec<_>>();
        let diagnostics = report
            .diagnostics
            .iter()
            .map(diagnostic_json)
            .collect::<Vec<_>>();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "directory": directory,
                "valid": report.is_valid(),
                "files": files,
                "diagnostics": diagnostics,
            }))?
        );
    } else {
        println!("规格检查: {}", directory.display());
        if report.files.is_empty() {
            println!("  没有用户 TOML 文件（按空目录处理）");
        }
        for file in &report.files {
            println!(
                "  {}\t{}\tnodes={}\toption_sets={}",
                if file.valid { "有效" } else { "无效" },
                file.path,
                file.node_count,
                file.option_set_count
            );
        }
        for diagnostic in &report.diagnostics {
            println!(
                "  [{}] {}: {}",
                diagnostic.severity, diagnostic.path, diagnostic.message
            );
        }
        println!(
            "结果: {}",
            if report.is_valid() {
                "有效"
            } else {
                "存在错误"
            }
        );
    }
    Ok(())
}

fn run_specs_command(command: SpecsCommand, config_path: Option<&Path>) -> Result<u32> {
    let settings = config::load(config_path)?;
    use blueberry::spec_packages::{self, Op};
    let dir = catalog_directory(&settings, config_path);
    let action = |op: Op, name: &str| -> Result<u32> {
        spec_packages::change(&dir, op, Some(name), None, None)?;
        Ok(0)
    };
    match command {
        SpecsCommand::Search { query } => {
            print!("{}", spec_packages::catalog(&dir, &query, false)?);
            Ok(0)
        }
        SpecsCommand::Info { name } => {
            print!("{}", spec_packages::catalog(&dir, &name, true)?);
            Ok(0)
        }
        SpecsCommand::Add { source, sha256 } => {
            spec_packages::change(&dir, Op::Add, Some(&source), None, sha256.as_deref())?;
            Ok(0)
        }
        SpecsCommand::Update { name, from, sha256 } => {
            spec_packages::change(
                &dir,
                Op::Update,
                name.as_deref(),
                from.as_deref(),
                sha256.as_deref(),
            )?;
            Ok(0)
        }
        SpecsCommand::Enable { name } => action(Op::Enable, &name),
        SpecsCommand::Disable { name } => action(Op::Disable, &name),
        SpecsCommand::Rollback { name } => action(Op::Rollback, &name),
        SpecsCommand::Remove { name } => action(Op::Remove, &name),
        SpecsCommand::Manage => {
            spec_packages::manage(&dir, &settings)?;
            Ok(0)
        }
        SpecsCommand::Init { name } => {
            let path = blueberry::sdk::init(&name)?;
            println!("已创建 {}", path.display());
            Ok(0)
        }
        SpecsCommand::Validate { file } => {
            let count = blueberry::spec_catalog::sdk_check(&file, false)?;
            println!("规格有效，包含 {count} 个用例");
            Ok(0)
        }
        SpecsCommand::Test { file } => {
            let count = blueberry::spec_catalog::sdk_check(&file, true)?;
            println!("通过 {count} 个补全用例");
            Ok(0)
        }
        SpecsCommand::Install { file } => {
            let dir = catalog_directory(&settings, config_path);
            let name = file.file_name().context("需要规格文件名")?;
            anyhow::ensure!(
                file.extension().is_some_and(|e| e == "toml")
                    && file.is_file()
                    && file.metadata()?.len() <= 2 * 1024 * 1024,
                "需要不超过 2 MiB 的本地 .toml 文件"
            );
            let data = blueberry::sdk::read_spec(&file)?.into_bytes();
            let stage = tempfile::tempdir()?;
            if dir.try_exists()? {
                for entry in std::fs::read_dir(&dir)? {
                    let entry = entry?;
                    if entry.path().extension().is_some_and(|e| e == "toml")
                        && entry.path().is_file()
                    {
                        anyhow::ensure!(entry.file_name() != name, "该规格已存在，不会覆盖");
                        std::fs::copy(entry.path(), stage.path().join(entry.file_name()))?;
                    }
                }
            }
            std::fs::write(stage.path().join(name), &data)?;
            let report = check_catalog_directory(stage.path(), true)?;
            if !report.is_valid() {
                print_check_report(stage.path(), &report, false)?;
                bail!("规格验证失败，未安装")
            }
            std::fs::create_dir_all(&dir)?;
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            tmp.write_all(&data)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(dir.join(name))
                .context("无法安装规格，目标可能已存在")?;
            println!("已安装 {}", dir.join(name).display());
            Ok(0)
        }
        SpecsCommand::Learn { command, context } => {
            let index = CommandIndex::discover();
            let path = index
                .executable(&command)
                .ok_or_else(|| anyhow!("找不到程序：{command}"))?;
            let entry = blueberry::knowledge::entry(&command, &path, &std::env::current_dir()?)
                .ok_or_else(|| anyhow!("无法解析此入口；请传入实际可执行文件路径"))?;
            let record = blueberry::knowledge::learn(
                entry,
                context,
                &blueberry::knowledge::cache_dir(),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .map_err(|e| anyhow!(e))?;
            println!("{}", serde_json::to_string_pretty(&record)?);
            Ok(if record.error.is_some() { 1 } else { 0 })
        }
        SpecsCommand::Forget { command } => {
            println!(
                "已清除 {} 条帮助缓存",
                blueberry::knowledge::forget(&blueberry::knowledge::cache_dir(), &command)?
            );
            Ok(0)
        }
        SpecsCommand::Check { directory, json } => {
            let explicit = directory.is_some();
            let directory = directory.unwrap_or_else(|| catalog_directory(&settings, config_path));
            let report = check_catalog_directory(&directory, explicit)?;
            print_check_report(&directory, &report, json)?;
            Ok(if report.is_valid() { 0 } else { 1 })
        }
        SpecsCommand::List { directory, json } => {
            let directory = directory.unwrap_or_else(|| catalog_directory(&settings, config_path));
            let catalog = load_catalog(&directory)?;
            let mut summaries = catalog.list();
            for root in
                blueberry_catalog::roots().filter(|root| catalog.canonical_command(root).is_none())
            {
                let commands = blueberry_catalog::lookup(root, &[], "").unwrap();
                let flags = blueberry_catalog::lookup(root, &[], "-").unwrap();
                summaries.push(blueberry::spec_catalog::SpecSummary {
                    path: root.into(),
                    description: blueberry_catalog::description(root).unwrap_or_default(),
                    source: if commands.supplement {
                        "blueberry:offline"
                    } else {
                        "fig@2.675.0"
                    }
                    .into(),
                    provider: None,
                    child_count: commands
                        .items
                        .iter()
                        .filter(|i| i.kind == blueberry_catalog::Kind::Command)
                        .count(),
                    option_count: flags.items.len(),
                    examples: vec![],
                });
            }
            summaries.sort_by(|a, b| a.path.cmp(&b.path));
            if json {
                let nodes = summaries
                    .iter()
                    .map(|summary| {
                        serde_json::json!({
                            "path": summary.path,
                            "description": summary.description,
                            "source": summary.source,
                            "provider": summary.provider,
                            "child_count": summary.child_count,
                            "option_count": summary.option_count,
                            "examples": summary.examples,
                        })
                    })
                    .collect::<Vec<_>>();
                let diagnostics = catalog
                    .diagnostics()
                    .iter()
                    .map(diagnostic_json)
                    .collect::<Vec<_>>();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "directory": directory,
                        "help_cache": blueberry::knowledge::records(&blueberry::knowledge::cache_dir()).iter().map(|r|serde_json::json!({"command":r.entry.command,"context":r.context,"source":r.entry.path,"adapter":r.page.adapter,"commands_complete":r.page.commands_complete,"options_complete":r.page.options_complete,"truncated":r.page.truncated,"stale":!blueberry::knowledge::current(r),"error":r.error})).collect::<Vec<_>>(),
                        "count": nodes.len(), "imported_contexts":blueberry_catalog::context_count(),
                        "nodes": nodes,
                        "diagnostics": diagnostics,
                    }))?
                );
            } else {
                print_help_status();
                println!(
                    "有效规格: {}（{} 个上下文）",
                    directory.display(),
                    summaries.len()
                );
                for summary in summaries {
                    println!(
                        "{}\t{}\tsource={}\tchildren={}\toptions={}\tprovider={}",
                        summary.path,
                        summary.description,
                        summary.source,
                        summary.child_count,
                        summary.option_count,
                        summary.provider.as_deref().unwrap_or("无")
                    );
                }
                for diagnostic in catalog.diagnostics() {
                    println!(
                        "  [{}] {}: {}",
                        diagnostic.severity, diagnostic.path, diagnostic.message
                    );
                }
            }
            Ok(0)
        }
    }
}

fn command_available(name: &str) -> bool {
    let Some(path) = env::var_os("PATH") else {
        return false;
    };
    let mut names = vec![name.to_owned()];
    if cfg!(windows) {
        names.extend([
            format!("{name}.exe"),
            format!("{name}.cmd"),
            format!("{name}.bat"),
        ]);
    }
    env::split_paths(&path).any(|directory| {
        names
            .iter()
            .any(|candidate| directory.join(candidate).is_file())
    })
}

fn print_help_status() {
    for r in blueberry::knowledge::records(&blueberry::knowledge::cache_dir()) {
        println!(
            "帮助：{} {} · {} · {} · adapter={} · commands={} · options={} · 入口：{}",
            r.entry.command,
            r.context.join(" "),
            if !blueberry::knowledge::current(&r) {
                "过期"
            } else if r.error.is_some() {
                "失败"
            } else {
                "可用"
            },
            r.error.as_deref().unwrap_or("本地帮助缓存"),
            r.page.adapter,
            r.page.commands_complete,
            r.page.options_complete,
            r.entry.path.display()
        );
    }
}
fn in_vscode() -> bool {
    env::var("TERM_PROGRAM").is_ok_and(|s| s.eq_ignore_ascii_case("vscode"))
        || env::var_os("VSCODE_PID").is_some()
}

fn run_doctor(
    config_path: Option<&Path>,
    json: bool,
    shell: Option<blueberry_cli::Shell>,
) -> Result<u32> {
    let capabilities = shell.map(blueberry::adapters::capabilities);
    if !json && let Some(summary) = &capabilities {
        println!("Shell  {summary}");
    }
    let adapter = env::var_os("BLUEBERRY_SESSION_DIR")
        .and_then(|directory| std::fs::read(PathBuf::from(directory).join("adapter.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let commands = match blueberry::hub::inspect_commands() {
        Ok(count) => serde_json::json!({"valid":true,"count":count}),
        Err(error) => serde_json::json!({"valid":false,"error":format!("{error:#}")}),
    };
    let build = serde_json::json!({
        "commit":env!("BLUEBERRY_BUILD_COMMIT"),
        "time_unix":env!("BLUEBERRY_BUILD_TIME_UNIX").parse::<u64>().unwrap_or(0),
        "profile":env!("BLUEBERRY_BUILD_PROFILE"),"dirty":env!("BLUEBERRY_BUILD_DIRTY")=="true",
        "allocation_diagnostics":cfg!(feature="allocation-diagnostics"),
        "default_host_mode": if cfg!(windows) { "direct" } else { "nested" }
    });
    #[cfg(windows)]
    let build = {
        let mut build = build;
        build["private_editors"] = blueberry::editor::build_identity();
        build["conpty"] = blueberry::conpty::build_identity();
        // Internal companion interface version, not a release-acceptance flag.
        build["companion_overlay_interface"] = serde_json::json!(4);
        build
    };
    if json {
        let path = config_path
            .map(Path::to_path_buf)
            .unwrap_or_else(config::default_path);
        let loaded = config::load(config_path);
        let english = loaded
            .as_ref()
            .is_ok_and(|settings| settings.ui.language.english());
        let mut value = match loaded {
            Ok(settings) => {
                serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"config":path,"valid":true,"cache":config::cache_dir(),"dynamic":settings.completion.dynamic,"keys":settings.keys,"tool_registry":blueberry::tool_registry::TOOLS.iter().map(|tool|serde_json::json!({"name":tool.name,"help":tool.help,"providers":tool.providers,"resources":tool.resources,"required":tool.required})).collect::<Vec<_>>(),"help_cache":blueberry::knowledge::records(&blueberry::knowledge::cache_dir()).iter().map(|record|serde_json::json!({"command":record.entry.command,"context":record.context,"adapter":record.page.adapter,"commands_complete":record.page.commands_complete,"options_complete":record.page.options_complete,"stale":!blueberry::knowledge::current(record),"error":record.error})).collect::<Vec<_>>() })
            }
            Err(error) => {
                serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"config":path,"valid":false,"error":format!("{error:#}")})
            }
        };
        value["build"] = build;
        value["conpty"] = adapter
            .as_ref()
            .map(|status| status["conpty"].clone())
            .unwrap_or(serde_json::Value::Null);
        value["shell_capabilities"] = capabilities.unwrap_or_default();
        value["shell"] = adapter
            .as_ref()
            .and_then(|status| status["shell_version"].as_str())
            .map(|version| serde_json::json!({"version":version}))
            .unwrap_or(serde_json::Value::Null);
        value["psreadline"] = adapter
            .as_ref()
            .and_then(|status| status["psreadline_version"].as_str())
            .map(|version| serde_json::json!({"version":version}))
            .unwrap_or(serde_json::Value::Null);
        value["offline_catalog"] = serde_json::json!({"version":blueberry_catalog::VERSION,"commands":blueberry_catalog::roots().count(),"contexts":blueberry_catalog::context_count()});
        value["terminal_capabilities"] = serde_json::json!({
            "vscode_suggest_possible_conflict":in_vscode(),
            "recommendation":if in_vscode(){Some("如出现两套候选菜单，可在 VS Code 中关闭 terminal.integrated.suggest.enabled。")}else{None},
            "compiled_interface":value["build"]["companion_overlay_interface"],
            "component":std::env::current_exe().ok().and_then(|exe|exe.parent().map(blueberry::terminal_component::status)),
            "connected":adapter.as_ref().map(|status|status["terminal_connected"].clone()),
            "rendering":adapter.as_ref().map(|status|status["terminal_restore"].clone()),
            "fallback_reason":adapter.as_ref().map(|status|status["terminal_fallback_reason"].clone())
        });
        value["editor"] = adapter.as_ref().map(|status| serde_json::json!({
            "mode":status["editor_mode"], "patch":status["editor_patch"],
            "dll_sha256":status["editor_dll_sha256"], "fallback_reason":status["editor_fallback_reason"]
        })).unwrap_or(serde_json::Value::Null);
        value["transport"] = adapter
            .as_ref()
            .and_then(|status| status["transport"].as_str())
            .map(|transport| serde_json::json!(transport))
            .unwrap_or(serde_json::Value::Null);
        let sources = env::var_os("BLUEBERRY_SESSION_DIR")
            .and_then(|directory| {
                std::fs::read(PathBuf::from(directory).join("data-sources.json")).ok()
            })
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .unwrap_or_default();
        value["command_index"] = sources["command_index"].clone();
        value["recovery"] = adapter
            .as_ref()
            .and_then(|status| {
                let reason = status["disabled_reason"].as_str().filter(|r| !r.is_empty())?;
                let exited = status["editor_exit_code"].as_u64();
                let restore = match (exited, english) {
                    (Some(_), true) => "The shell exited. No commands were replayed. Open the same launcher again. Check the last command's effects before retrying.",
                    (Some(_), false) => "Shell 已退出，未重放命令。请从原入口打开新会话，重试前先检查上一条命令是否已经生效。",
                    (None, true) => "Native editing is still available. Exit this shell before restarting the standalone launcher.",
                    (None, false) => "原生编辑仍可使用。退出当前子会话后可重新启动独立入口。",
                };
                let mut recovery = serde_json::json!({"reason":reason,"action":"blueberry run --no-profile","restore":restore});
                if let Some(code) = exited {
                    recovery["editor_exit_code"] = code.into();
                    if code == u64::from(blueberry::status::CLR_EXCEPTION_EXIT) {
                        recovery["check"] = blueberry::status::interrupt_check(english).into();
                        recovery["reference"] =
                            "https://github.com/PowerShell/PowerShell/issues/28299".into();
                    }
                }
                Some(recovery)
            })
            .unwrap_or_default();
        value["providers"] = serde_json::json!({
            "active": sources["provider"], "lanes": sources["lanes"],
            "observed": !sources.is_null()
        });
        value["commands"] = commands;
        value["command_sources"] = adapter
            .as_ref()
            .map(|status| {
                serde_json::json!({
                    "session":status["session_commands"], "system":status["system_commands"]
                })
            })
            .unwrap_or(serde_json::Value::Null);
        value["host_mode"] = adapter
            .as_ref()
            .and_then(|status| status["host_mode"].as_str())
            .map(|mode| serde_json::json!(mode))
            .or_else(|| {
                env::var("BLUEBERRY_HOST_MODE")
                    .ok()
                    .map(|mode| serde_json::json!(mode))
            })
            .unwrap_or(serde_json::Value::Null);
        value["automatic_menu"] = adapter
            .as_ref()
            .and_then(|status| status["automatic_menu"].as_bool())
            .map(|enabled| serde_json::json!(enabled))
            .unwrap_or(serde_json::Value::Null);
        value["automatic_menu_disabled_reason"] = adapter
            .as_ref()
            .and_then(|status| status["disabled_reason"].as_str())
            .map(|reason| serde_json::json!(reason))
            .unwrap_or(serde_json::Value::Null);
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(if value["valid"] == true { 0 } else { 1 });
    }
    print_help_status();
    println!(
        "Build: {} @ {} (Unix UTC)",
        env!("BLUEBERRY_BUILD_COMMIT"),
        env!("BLUEBERRY_BUILD_TIME_UNIX")
    );
    if let Some(adapter) = &adapter {
        println!(
            "Shell: {} · PSReadLine: {} · Transport: {}",
            adapter["shell_version"], adapter["psreadline_version"], adapter["transport"]
        );
        for source in ["session_commands", "system_commands"] {
            if !adapter[source].is_null() {
                println!("{source}: {}", adapter[source]);
            }
        }
    }
    if commands["valid"] == true {
        println!("Commands: {} saved items", commands["count"]);
    } else {
        println!("Commands: error: {}", commands["error"]);
    }
    let path = config_path
        .map(Path::to_path_buf)
        .unwrap_or_else(config::default_path);
    let settings = match config::load(config_path) {
        Ok(settings) => settings,
        Err(error) => {
            println!("Blueberry {}", env!("CARGO_PKG_VERSION"));
            println!("Config: {}", path.display());
            println!("Config status: error: {error:#}");
            println!("Key diagnostics: 无法读取或验证配置，因此未启用快捷键");
            return Ok(1);
        }
    };
    if adapter
        .as_ref()
        .and_then(|s| s["editor_exit_code"].as_u64())
        == Some(u64::from(blueberry::status::CLR_EXCEPTION_EXIT))
    {
        let english = settings.ui.language.english();
        println!("{}", blueberry::status::clr_exit_notice(english));
        println!("{}", blueberry::status::interrupt_check(english));
    }
    let specs = catalog_directory(&settings, config_path);
    let catalog = load_catalog(&specs)?;
    let report = match Catalog::check_dir(&specs) {
        Ok(report) => report,
        Err(CatalogLoadError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            empty_check_report()
        }
        Err(error) => return Err(load_catalog_error(error)),
    };
    let spec_errors = catalog
        .diagnostics()
        .iter()
        .filter(|diagnostic| {
            diagnostic.severity == blueberry::spec_catalog::DiagnosticSeverity::Error
        })
        .count();
    let learning_path = config::statistics_path();
    let learning_state = if settings.learning.enabled {
        if learning_path.is_file() {
            format!("enabled; file={}", learning_path.display())
        } else {
            format!(
                "enabled; file={} (not created yet)",
                learning_path.display()
            )
        }
    } else {
        "disabled".to_owned()
    };
    if in_vscode() {
        println!("检测到 VS Code，如有两套菜单可关闭 terminal.integrated.suggest.enabled。");
    }
    println!(
        "离线扩展规格  {} 个命令，{} 个上下文",
        blueberry_catalog::roots().count(),
        blueberry_catalog::context_count()
    );
    let (builtin_catalog_name, builtin_catalog_version) = Catalog::builtin_metadata();
    println!(
        "Blueberry {}\nPlatform: {} / {}\nConfig: {}\nCache: {}\nSpecs: {}\nEffective contexts: {}\nSpec files: {}\nSpec diagnostics: {}\nMax candidates: {}\nCompletion: fuzzy={} dynamic={}\nKeys: trigger={} native={} search={} details={} refresh={} reload={} protocol={}\nKey status: valid\nLearning: {}\nData sources:",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        path.display(),
        config::cache_dir().display(),
        specs.display(),
        catalog.list().len(),
        report.files.len(),
        spec_errors,
        settings.completion.max_results,
        settings.completion.fuzzy,
        settings.completion.dynamic,
        settings.keys.trigger,
        settings.keys.native,
        settings.keys.search,
        settings.keys.details,
        settings.keys.refresh,
        settings.keys.reload,
        settings.keys.protocol_prefix,
        learning_state
    );
    println!(
        "Built-in catalog: {} v{}",
        builtin_catalog_name, builtin_catalog_version
    );
    if let Some(session) = env::var_os("BLUEBERRY_SESSION_DIR") {
        let session = PathBuf::from(session);
        if let Ok(bytes) = std::fs::read(session.join("adapter.json"))
            && let Ok(status) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            println!(
                "Current adapter: ready={} protocol={} PSReadLine available={}",
                status["ready"], status["protocol_version"], status["psreadline"]
            );
            println!(
                "Current key availability: {}",
                status["capabilities"]["public_keys"]
            );
            println!("Internal handlers: {}", status["key_handlers"]);
            println!("Current transport: {}", status["transport"]);
        }
        if let Ok(bytes) = std::fs::read(session.join("data-sources.json"))
            && let Ok(status) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            println!("最近返回的数据源状态（候选数量、完整性和诊断）: {status}");
        }
    } else {
        println!(
            "Current key bindings: run doctor inside Blueberry to inspect the active session."
        );
    }
    for (label, command) in [
        ("git", "git"),
        ("cargo", "cargo"),
        ("npm", "npm"),
        ("pnpm", "pnpm"),
        ("PowerShell", "pwsh"),
    ] {
        println!(
            "  {label}: {} (fixed offline provider; no script execution)",
            if command_available(command) {
                "available"
            } else {
                "not found; static candidates remain available"
            }
        );
    }
    if !catalog.diagnostics().is_empty() {
        println!("Spec diagnostics:");
        for diagnostic in catalog.diagnostics() {
            println!(
                "  [{}] {}: {}",
                diagnostic.severity, diagnostic.path, diagnostic.message
            );
        }
    }
    Ok(if spec_errors != 0 || !report.is_valid() {
        1
    } else {
        0
    })
}

fn execute() -> Result<u32> {
    #[cfg(unix)]
    if std::env::args_os().nth(1).is_some_and(|s| s == "__editor") {
        return blueberry::unix::interact();
    }
    let process_entry = blueberry::trace::qpc_now();
    let cli = Cli::parse();
    // Clap builds the entire command tree. Resolve defaults only for the
    // selected command so explicit paths and unrelated commands skip PATH I/O.
    match cli.command.unwrap_or(Command::Run {
        integration: None,
        shell: None,
        no_profile: false,
        data_dir: None,
        trace: None,
        transport: None,
        host_mode: None,
        psreadline_version: None,
    }) {
        Command::Init { shell } => {
            print!("{}", blueberry::adapters::init(shell));
            Ok(0)
        }
        Command::Migrate(opts) => blueberry::migration::run(cli.config.as_deref(), opts),
        Command::History(options) => {
            use blueberry_cli::Scope;
            let settings = config::load(cli.config.as_deref())?;
            anyhow::ensure!(!settings.history.is_private(), "隐私模式已禁用历史记录");
            let path = config::journal_path(cli.config.as_deref());
            let cwd = env::current_dir()?;
            let root = blueberry_history::project(&cwd);
            let query = options.query.unwrap_or_default().to_lowercase();
            let entries = blueberry_history::read(&path)?
                .into_iter()
                .rev()
                .filter(|e| {
                    let matches = match options.scope {
                        Scope::All => true,
                        Scope::Project => e.project == root,
                        Scope::Directory => e.cwd == cwd,
                        Scope::Session => options.session.as_ref() == Some(&e.session),
                    };
                    matches
                        && (!options.success || e.success == Some(true))
                        && e.line.to_lowercase().contains(&query)
                })
                .take(options.limit as usize)
                .collect::<Vec<_>>();
            if options.json {
                println!("{}", serde_json::to_string_pretty(&entries)?)
            } else if entries.is_empty() && !settings.history.record {
                println!("本地历史记录默认关闭，可在 [history] 中设置 record = true。")
            } else {
                for e in entries {
                    println!(
                        "{}\t{}",
                        match e.success {
                            Some(true) => "✓",
                            Some(false) => "×",
                            None => "?",
                        },
                        e.line
                    )
                }
            }
            Ok(0)
        }
        Command::Guide(options) => blueberry::hub::guide(cli.config.as_deref(), options),
        Command::Upgrade(options) => blueberry::maintenance::run("Upgrade", Some(options)),
        Command::Rollback => blueberry::maintenance::run("Rollback", None),
        Command::Uninstall => blueberry::maintenance::run("Uninstall", None),
        Command::Maintenance { command } => blueberry::maintenance::run(
            match command {
                blueberry::maintenance::Maintenance::Status => "Status",
                blueberry::maintenance::Maintenance::Cancel => "Cancel",
            },
            None,
        ),
        #[cfg(windows)]
        Command::ProductProbe {
            shell,
            iterations,
            host_mode,
            host_executable,
            profile_entry,
            profile_fixture,
            cache_state,
            diagnostic_trace_directory,
            output,
        } => {
            let shell = shell.unwrap_or_else(blueberry::pty::default_shell);
            let report = blueberry::product_probe::run_with_options(
                &host_executable.unwrap_or(std::env::current_exe()?),
                &shell,
                iterations,
                match host_mode {
                    host::HostMode::Direct => "direct",
                    host::HostMode::Nested => "nested",
                },
                diagnostic_trace_directory.as_deref(),
                blueberry::product_probe::EntryOptions {
                    profile_entry,
                    profile_fixture: profile_fixture.as_deref(),
                    cache_state,
                },
            )?;
            let text = serde_json::to_string_pretty(&report)?;
            if let Some(path) = output {
                std::fs::write(path, &text)?;
            }
            println!("{text}");
            Ok(0)
        }
        Command::Run {
            integration,
            shell,
            no_profile,
            data_dir,
            trace,
            transport,
            host_mode,
            psreadline_version,
        } => {
            let shell = blueberry::adapters::executable(
                shell.unwrap_or_else(blueberry::adapters::default_shell),
            );
            if let Some(kind) = blueberry::adapters::standalone(&shell) {
                anyhow::ensure!(
                    host_mode.is_none()
                        && transport.is_none()
                        && psreadline_version.is_none()
                        && trace.is_none()
                        && data_dir.is_none(),
                    "这些宿主选项仅支持 Windows PowerShell 专用会话"
                );
                return blueberry::adapters::run(
                    &shell,
                    kind,
                    no_profile,
                    cli.config.as_deref(),
                    integration.unwrap_or_else(|| blueberry::adapters::default_integration(kind)),
                );
            }
            if integration == Some(blueberry::adapters::Integration::Native) {
                return blueberry::adapters::run(
                    &shell,
                    blueberry_cli::Shell::Pwsh,
                    no_profile,
                    cli.config.as_deref(),
                    blueberry::adapters::Integration::Native,
                );
            }
            let trace = blueberry::trace::Trace::open(trace.as_deref())?;
            if trace.enabled()
                && let Some(entry) = process_entry
            {
                if let Some(hook) = std::env::var("BLUEBERRY_PROFILE_HOOK_QPC")
                    .ok()
                    .and_then(|value| value.parse::<i64>().ok())
                    .filter(|qpc| (1..=entry).contains(qpc))
                {
                    trace.point("profile_hook_entry", None, None, hook);
                }
                trace.point("blueberry_process_entry", None, None, entry);
            }
            trace.mark("run_maintenance_begin");
            blueberry::maintenance::resume_before_run()?;
            trace.mark("run_maintenance_end");
            let (mode, transport) = host::resolve_host(host_mode, transport)?;
            if !no_profile && mode == host::HostMode::Nested {
                blueberry::setup::show_first_hint(&config::load(cli.config.as_deref())?);
            }
            anyhow::ensure!(
                psreadline_version.is_none() || mode == host::HostMode::Direct,
                "--psreadline-version requires --host-mode direct"
            );
            let options = host::RunOptions {
                shell,
                no_profile,
                config_path: cli.config,
                data_dir: data_dir.unwrap_or_else(config::cache_dir),
                trace,
                transport,
                psreadline_version: psreadline_version.unwrap_or_default(),
            };
            options.trace.mark("run_options_ready");
            match mode {
                host::HostMode::Nested => host::run(options),
                #[cfg(windows)]
                host::HostMode::Direct => host::direct::run(options),
                #[cfg(not(windows))]
                host::HostMode::Direct => anyhow::bail!("direct host is only supported on Windows"),
            }
        }
        #[cfg(windows)]
        Command::ProfileService { pid, shell, editor } => {
            use std::io::IsTerminal;
            anyhow::ensure!(
                !std::io::stdout().is_terminal(),
                "profile service requires a redirected handshake"
            );
            blueberry::maintenance::resume_before_run()?;
            let data_dir = if env::var("BLUEBERRY_NO_HISTORY").as_deref() == Ok("1") {
                env::var_os("BLUEBERRY_PROFILE_PROBE_DATA").map(PathBuf::from)
            } else {
                None
            }
            .unwrap_or_else(config::cache_dir);
            let trace_path = env::var_os("BLUEBERRY_PROFILE_TRACE")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from);
            let trace = blueberry::trace::Trace::open(trace_path.as_deref())?;
            if trace.enabled()
                && let Some(entry) = process_entry
            {
                for (variable, stage) in [
                    ("BLUEBERRY_PROFILE_HOOK_QPC", "profile_hook_entry"),
                    ("BLUEBERRY_PROFILE_EDITOR_QPC", "profile_editor_ready"),
                    ("BLUEBERRY_PROFILE_BRIDGE_QPC", "profile_bridge_loaded"),
                ] {
                    if let Some(qpc) = env::var(variable)
                        .ok()
                        .and_then(|value| value.parse::<i64>().ok())
                        .filter(|qpc| (1..=entry).contains(qpc))
                    {
                        trace.point(stage, None, None, qpc);
                    }
                }
                trace.point("blueberry_process_entry", None, None, entry);
                trace.point("attached_service_entry", None, None, entry);
            }
            host::direct::attach(
                host::RunOptions {
                    shell,
                    no_profile: false,
                    config_path: cli.config,
                    data_dir,
                    trace,
                    transport: host::Transport::Pipe,
                    psreadline_version: editor,
                },
                pid,
            )
        }
        Command::Startup {
            action,
            profile,
            owned_only,
        } => {
            let action = match action {
                #[cfg(windows)]
                StartupAction::Prepare => {
                    anyhow::ensure!(
                        profile.is_none() && !owned_only,
                        "startup prepare does not accept profile options"
                    );
                    blueberry::editor::prepare_standalone()?;
                    println!("Prepared standalone PowerShell editor DLLs.");
                    return Ok(0);
                }
                #[cfg(windows)]
                StartupAction::StagePackage => {
                    anyhow::ensure!(
                        profile.is_none() && !owned_only,
                        "staging the standalone package does not accept profile options"
                    );
                    blueberry::editor::stage_package_editors()?;
                    return Ok(0);
                }
                StartupAction::PrepareRollback => "prepare-rollback",
                StartupAction::Enable => "enable",
                StartupAction::Disable => "disable",
                StartupAction::Status => "status",
            };
            blueberry::startup::run(action, profile.as_deref(), owned_only)
        }
        Command::Fix {
            line,
            error,
            json,
            shell,
        } => {
            let english = config::load(cli.config.as_deref())?.english(&line);
            let mut rows = blueberry::fix::suggest_for(&line, &error, shell);
            if english {
                for row in &mut rows {
                    row.english();
                }
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?)
            } else if rows.is_empty() {
                println!(
                    "{}",
                    if english {
                        "No reliable suggestion. Include the command and one error line."
                    } else {
                        "暂时没有可靠的建议。请提供对应命令和一行错误信息。"
                    }
                )
            } else {
                for row in rows {
                    println!("{}", row.details());
                    if let Some(command) = row.command {
                        println!(
                            "{}  {command}",
                            if english {
                                "Suggested check"
                            } else {
                                "建议检查"
                            }
                        )
                    }
                }
            }
            Ok(0)
        }
        Command::Inspect {
            shell,
            line,
            cursor,
            cwd,
            json,
        } => {
            let cursor = cursor.unwrap_or(line.len());
            validate_cursor(&line, cursor)?;
            let settings = config::load(cli.config.as_deref())?;
            let path = catalog_directory(&settings, cli.config.as_deref());
            let custom = path
                .try_exists()?
                .then(|| load_catalog(&path))
                .transpose()?;
            let model = blueberry::command::CommandModel::parse_for(
                &line,
                cursor,
                custom.as_ref().unwrap_or(Catalog::builtin()),
                shell,
            )
            .context("无法可靠解析该命令或光标所在片段，保留原文")?;
            let check_project =
                settings.diagnostics.project && settings.dynamic_for(&model.command);
            let mut result =
                blueberry::inspect::inspect(model, check_project.then_some(cwd.as_path()));
            if settings.english(&line) {
                result.english();
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?)
            } else {
                for row in result.explanation {
                    println!("{row}")
                }
                for d in result.diagnostics {
                    println!("[{}] {}  {}", d.severity, d.message, d.advice)
                }
                if let Some(h) = result.help {
                    println!("{}", h.details(settings.english(&line)))
                }
            }
            Ok(0)
        }
        Command::Complete {
            line,
            stdin,
            shell,
            words,
            cursor,
            cwd,
            json,
            explain,
        } => {
            let config_file = cli.config.or_else(|| {
                if stdin {
                    env::var_os("BLUEBERRY_ADAPTER_CONFIG").map(PathBuf::from)
                } else {
                    None
                }
            });
            let settings = config::load(config_file.as_deref())?;
            let cwd = cwd.unwrap_or(std::env::current_dir()?);
            let line = if stdin {
                use std::io::Read;
                let mut input = String::new();
                std::io::stdin()
                    .take(1024 * 1024 + 1)
                    .read_to_string(&mut input)?;
                anyhow::ensure!(input.len() <= 1024 * 1024, "输入行过长");
                input.trim_end_matches(['\r', '\n']).to_owned()
            } else {
                line.context("需要输入行")?
            };
            let cursor = cursor.unwrap_or(line.len());
            validate_cursor(&line, cursor)?;
            let run = complete_line(
                &settings,
                config_file.as_deref(),
                &line,
                cursor,
                &cwd,
                shell,
                words,
            )?;
            if words {
                for c in &run.completion.candidates {
                    if !c.insert_text.is_empty() && !c.insert_text.chars().any(char::is_control) {
                        println!("{}", c.insert_text)
                    }
                }
            } else if explain {
                print_completion_explanation(&run, json)?;
            } else if json {
                println!("{}", serde_json::to_string_pretty(&run.completion)?);
            } else {
                for candidate in run.completion.candidates {
                    println!("{}\t{}", candidate.label, candidate.description);
                }
            }
            Ok(0)
        }
        Command::Specs { command } => run_specs_command(command, cli.config.as_deref()),
        Command::Config {
            command: ConfigCommand::Edit,
        } => blueberry::settings::run(cli.config.as_deref()),
        Command::Config {
            command: ConfigCommand::Init { output },
        } => {
            let path = output.or(cli.config).unwrap_or_else(config::default_path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .with_context(|| format!("Will not overwrite {}", path.display()))?;
            file.write_all(config::example().as_bytes())?;
            println!("{}", path.display());
            Ok(0)
        }
        Command::Config {
            command: ConfigCommand::Check,
        } => {
            let settings = config::load(cli.config.as_deref())?;
            settings.validate()?;
            println!(
                "Configuration valid: {}",
                cli.config.unwrap_or_else(config::default_path).display()
            );
            Ok(0)
        }
        Command::Theme => {
            let settings = config::load(cli.config.as_deref())?;
            let result = CommandIndex::discover().complete_with_descriptions(
                "git ",
                4,
                &std::env::current_dir()?,
                20,
                &settings.descriptions,
            );
            let frame = blueberry::menu::render(&result.candidates, 0, "", 100, &settings);
            for line in frame.lines {
                println!("{line}");
            }
            Ok(0)
        }
        Command::Terminal {
            action,
            package,
            install_root,
        } => blueberry::terminal_component::run(action, package, install_root),
        Command::TerminalProfile {
            shell,
            install,
            status,
            remove,
        } => {
            let executable = std::env::current_exe()?;
            let profile = blueberry::terminal_profile::profile(&executable, shell.as_deref())?;
            let output = if install || status || remove {
                let root =
                    std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is unavailable")?;
                blueberry::terminal_profile::manage(Path::new(&root), profile, install, remove)?
            } else {
                profile
            };
            println!("{}", serde_json::to_string_pretty(&output)?);
            Ok(0)
        }
        Command::Doctor { json, shell } => run_doctor(cli.config.as_deref(), json, shell),
        Command::Tools { json } => blueberry::tools_ui::run(cli.config.as_deref(), json),
        Command::Setup => blueberry::setup::run(cli.config.as_deref()),
        Command::Hub {
            query,
            add,
            command,
            remove,
        } => {
            if let (Some(name), Some(command)) = (add, command) {
                blueberry::hub::add_favorite(&name, &command)?;
                Ok(0)
            } else if let Some(name) = remove {
                blueberry::hub::remove_favorite(&name)?;
                Ok(0)
            } else {
                blueberry::hub::run(cli.config.as_deref(), query.as_deref())
            }
        }
        Command::Packs { command } => {
            match command {
                PacksCommand::List => blueberry::packs::list()?,
                PacksCommand::Review => blueberry::packs::review()?,
                PacksCommand::Approve { digest } => blueberry::packs::approve(&digest)?,
                PacksCommand::Revoke => blueberry::packs::revoke()?,
            }
            Ok(0)
        }
        Command::Learning {
            command: LearningCommand::Clear,
        } => {
            let path = config::statistics_path();
            let learning = Learning::new(path.clone());
            learning.clear().context("无法清除本地补全选择统计")?;
            drop(learning);
            println!("已清除本地补全选择统计: {}", path.display());
            Ok(0)
        }
        Command::BetaProbe {
            shell,
            samples,
            transport,
            host_mode,
            no_descriptions,
            host_executable,
            diagnostic_trace_directory,
            output,
        } => {
            let shell = shell.unwrap_or_else(blueberry::pty::default_shell);
            let report = blueberry::beta_metrics::run_traced(
                &host_executable.unwrap_or(std::env::current_exe()?),
                &shell,
                samples,
                !no_descriptions,
                match transport {
                    host::Transport::Osc => "osc",
                    host::Transport::Pipe => "pipe",
                },
                match host_mode {
                    host::HostMode::Direct => "direct",
                    host::HostMode::Nested => "nested",
                },
                diagnostic_trace_directory.as_deref(),
            )?;
            let text = serde_json::to_string_pretty(&report)?;
            if let Some(path) = output {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, &text)?;
            }
            println!("{text}");
            Ok(0)
        }
        #[cfg(windows)]
        Command::LayerProbe {
            shell,
            samples,
            output,
        } => {
            let shell = shell.unwrap_or_else(blueberry::pty::default_shell);
            let report =
                blueberry::latency_layers::run(&std::env::current_exe()?, &shell, samples)?;
            let text = serde_json::to_string_pretty(&report)?;
            if let Some(path) = output {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, &text)?;
            }
            println!("{text}");
            Ok(0)
        }
        #[cfg(windows)]
        Command::LayerPassthrough { shell } => blueberry::latency_layers::passthrough(&shell),
        #[cfg(windows)]
        Command::LayerDirectService { shell, report } => {
            blueberry::latency_layers::direct_service(&shell, &report)
        }
        Command::Probe {
            shell,
            iterations,
            with_profile,
            host,
            no_descriptions,
            host_executable,
            trace_dir,
            adapter_script,
            output,
        } => {
            let shell = shell.unwrap_or_else(blueberry::pty::default_shell);
            let report = if host {
                blueberry::metrics::host_probe_traced(
                    &host_executable.unwrap_or(std::env::current_exe()?),
                    &shell,
                    iterations,
                    !no_descriptions,
                    trace_dir.as_deref(),
                )?
            } else {
                probe::run_with_adapter(
                    &shell,
                    iterations,
                    !with_profile,
                    adapter_script.as_deref(),
                )?
            };
            let text = serde_json::to_string_pretty(&report)?;
            if let Some(path) = output {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, &text)?;
            }
            println!("{text}");
            Ok(0)
        }
    }
}
fn main() -> std::process::ExitCode {
    match execute() {
        // ExitCode::from(u8) loses native Windows status values such as
        // 0xE0434352. All session guards have been dropped by execute().
        #[cfg(windows)]
        Ok(code) if code > u8::MAX as u32 => std::process::exit(code as i32),
        Ok(code) => std::process::ExitCode::from(code.min(255) as u8),
        Err(error) => {
            eprintln!("blueberry: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn parsing_does_not_resolve_shell_paths() {
        let cli = Cli::command();
        for name in [
            "run",
            "probe",
            "beta-probe",
            #[cfg(windows)]
            "product-probe",
            #[cfg(windows)]
            "layer-probe",
        ] {
            let shell = cli
                .find_subcommand(name)
                .unwrap()
                .get_arguments()
                .find(|a| a.get_id() == "shell")
                .unwrap();
            assert!(
                !shell.is_required_set() && shell.get_default_values().is_empty(),
                "{name}"
            );
        }
        let explicit = "tools/试用 shell/pwsh";
        let parsed = Cli::try_parse_from(["blueberry", "run", "--shell", explicit]).unwrap();
        assert!(
            matches!(parsed.command, Some(Command::Run { shell: Some(p), .. }) if p == Path::new(explicit))
        );
        let omitted = Cli::try_parse_from(["blueberry", "run"]).unwrap();
        assert!(matches!(
            omitted.command,
            Some(Command::Run { shell: None, .. })
        ));
    }
}
