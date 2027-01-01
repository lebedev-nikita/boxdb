use boxdb::{
    CheckMode, CheckStatus, Database, Error, Format, QueryResult, Result, SchemaFormat,
    migrations::{MigrationSet, MigrationState},
};
use clap::{Parser, Subcommand};
use std::{
    fs,
    io::{self, BufRead, IsTerminal, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(
    name = "boxdb",
    version,
    about = "Extended SQLite client with typed columns and readable YAML stream storage",
    subcommand_precedence_over_arg = true,
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Database file, or :memory: (the default).
    database: Option<PathBuf>,
    /// Format for a new file; existing files are detected automatically.
    #[arg(long, value_enum, default_value = "binary")]
    format: Format,
    /// Execute SQL and exit.
    #[arg(short = 'e', long)]
    execute: Option<String>,
    /// Emit one typed JSON result per query.
    #[arg(long)]
    json: bool,
}
#[derive(Subcommand)]
enum Command {
    /// Rebuild indexes from readable tables into a new binary database.
    Repair {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, required = true)]
        rebuild_indexes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Salvage available data into a new database; completeness is not guaranteed.
    Recover {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, value_enum, default_value = "binary")]
        format: Format,
        #[arg(long)]
        json: bool,
    },
    /// Check an existing database without changing it.
    Check {
        database: PathBuf,
        #[arg(long, conflicts_with = "full")]
        quick: bool,
        #[arg(long)]
        full: bool,
        #[arg(long)]
        json: bool,
    },
    /// Inspect and export database schemas.
    Schema {
        #[command(subcommand)]
        command: SchemaCommand,
    },
    /// Create and apply versioned SQL migrations.
    Migrate {
        #[command(subcommand)]
        command: MigrationCommand,
    },
    /// Copy a database into a different storage format. Destination must be new.
    Convert {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, value_enum)]
        format: Format,
    },
    /// Format BoxDB SQL files or stdin.
    Fmt {
        /// SQL files or directories to format.
        paths: Vec<PathBuf>,
        /// Read SQL from stdin and write formatted SQL to stdout.
        #[arg(long, conflicts_with = "paths")]
        stdin: bool,
        /// Virtual path used in diagnostics when reading from --stdin.
        #[arg(long, requires = "stdin")]
        stdin_path: Option<PathBuf>,
        /// Check whether SQL is formatted without modifying files.
        #[arg(long)]
        check: bool,
    },
    /// Lint BoxDB SQL files, migration directories, or stdin.
    Lint {
        /// SQL files or directories to lint.
        paths: Vec<PathBuf>,
        /// SQL file, migration directory, or boxdb-schema YAML file providing schema metadata.
        #[arg(long)]
        schema: Option<PathBuf>,
        /// Verify every migration has a non-empty, executable migrate:down rollback.
        #[arg(long)]
        check_down: bool,
        /// Target storage format for compatibility checks.
        #[arg(long, value_enum, default_value = "binary")]
        format: Format,
        /// Emit a JSON lint report.
        #[arg(long)]
        json: bool,
        /// Read SQL from stdin instead of files.
        #[arg(long, conflicts_with = "paths")]
        stdin: bool,
        /// Virtual path used in diagnostics when reading from --stdin.
        #[arg(long, requires = "stdin")]
        stdin_path: Option<PathBuf>,
    },
}
#[derive(Subcommand)]
enum SchemaCommand {
    /// Export user schema without internal tables or application rows.
    Dump {
        database: PathBuf,
        #[arg(long, value_enum, default_value = "sql")]
        format: SchemaFormat,
    },
}
#[derive(Subcommand)]
enum MigrationCommand {
    /// Create a VERSION_NAME.sql template without opening a database.
    New {
        name: String,
        #[arg(long, default_value = "db/migrations")]
        dir: PathBuf,
    },
    /// List applied and pending migrations without changing the database.
    Status {
        database: PathBuf,
        #[arg(long, default_value = "db/migrations")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
        /// Exit with status 1 if migrations are pending.
        #[arg(long)]
        check: bool,
    },
    /// Roll back the latest applied migration. The database must exist.
    Down {
        database: PathBuf,
        #[arg(long, default_value = "db/migrations")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Apply all pending migrations, creating the database if necessary.
    Up {
        database: PathBuf,
        #[arg(long, default_value = "db/migrations")]
        dir: PathBuf,
        #[arg(long, value_enum, default_value = "binary")]
        format: Format,
        #[arg(long)]
        json: bool,
    },
}
fn main() {
    let cli = Cli::parse();
    let json = cli.json
        || matches!(
            &cli.command,
            Some(
                Command::Check { json: true, .. }
                    | Command::Repair { json: true, .. }
                    | Command::Recover { json: true, .. }
                    | Command::Lint { json: true, .. }
            )
        );
    match run(cli) {
        Ok(0) => {}
        Ok(code) => std::process::exit(code),
        Err(error) => {
            if json {
                eprintln!(
                    "{}",
                    serde_json::to_string(&error).expect("serialize error")
                );
            } else {
                eprintln!("boxdb: {error}");
            }
            std::process::exit(1);
        }
    }
}
fn run(cli: Cli) -> Result<i32> {
    if let Some(command) = cli.command {
        return match command {
            Command::Repair {
                source,
                destination,
                json,
                ..
            } => print_recovery(&Database::repair_file(source, destination)?, json).map(|()| 0),
            Command::Recover {
                source,
                destination,
                format,
                json,
            } => print_recovery(&Database::recover_file(source, destination, format)?, json)
                .map(|()| 0),
            Command::Check {
                database,
                quick,
                json,
                ..
            } => {
                let report = Database::check_file(
                    database,
                    if quick {
                        CheckMode::Quick
                    } else {
                        CheckMode::Full
                    },
                )?;
                if json {
                    println!("{}", serde_json::to_string(&report)?);
                } else {
                    println!("{:?} (complete: {})", report.status, report.complete);
                    for issue in &report.issues {
                        println!("{}: {}: {}", issue.check, issue.code, issue.message);
                    }
                }
                if report.status != CheckStatus::Valid {
                    return Err(
                        Error::new("database check did not pass".into()).with_context("check")
                    );
                }
                Ok(0)
            }
            Command::Schema {
                command: SchemaCommand::Dump { database, format },
            } => {
                io::stdout()
                    .lock()
                    .write_all(&Database::dump_schema_file(database, format)?)?;
                Ok(0)
            }
            Command::Migrate {
                command: MigrationCommand::New { name, dir },
            } => {
                println!("{}", MigrationSet::create(dir, &name)?.display());
                Ok(0)
            }
            Command::Migrate {
                command:
                    MigrationCommand::Status {
                        database,
                        dir,
                        json,
                        check,
                    },
            } => {
                let statuses = MigrationSet::read(dir)?.status_file(database)?;
                if json {
                    println!("{}", serde_json::to_string(&statuses)?);
                } else {
                    println!("VERSION\tNAME\tSTATE");
                    for status in &statuses {
                        println!(
                            "{}\t{}\t{}",
                            status.migration.version,
                            status.migration.name,
                            if status.state == MigrationState::Applied {
                                "applied"
                            } else {
                                "pending"
                            }
                        );
                    }
                    let applied = statuses
                        .iter()
                        .filter(|s| s.state == MigrationState::Applied)
                        .count();
                    println!("\n{applied} applied, {} pending", statuses.len() - applied);
                }
                if check && statuses.iter().any(|s| s.state == MigrationState::Pending) {
                    return Err(Error::new("pending migrations".into()));
                }
                Ok(0)
            }
            Command::Migrate {
                command:
                    MigrationCommand::Down {
                        database,
                        dir,
                        json,
                    },
            } => {
                if !database.is_file() {
                    return Err(Error::new("database not found".into()));
                }
                let migrations = MigrationSet::read(dir)?;
                let mut db = Database::open(database, Format::Binary)?;
                let reverted: Vec<_> = migrations.down(&mut db)?.into_iter().collect();
                if json {
                    println!("{}", serde_json::to_string(&reverted)?);
                } else {
                    for migration in reverted {
                        println!("Reverted {} {}", migration.version, migration.name);
                    }
                }
                Ok(0)
            }
            Command::Migrate {
                command:
                    MigrationCommand::Up {
                        database,
                        dir,
                        format,
                        json,
                    },
            } => {
                let migrations = MigrationSet::read(dir)?;
                let mut db = Database::open(database, format)?;
                let applied = migrations.up(&mut db)?;
                if json {
                    println!("{}", serde_json::to_string(&applied)?);
                } else {
                    for migration in applied {
                        println!("Applied {} {}", migration.version, migration.name);
                    }
                }
                Ok(0)
            }
            Command::Convert {
                source,
                destination,
                format,
            } => {
                if !source.is_file() {
                    return Err(Error::new("source database not found".into()));
                }
                Database::convert(source, destination, format)?;
                Ok(0)
            }
            Command::Fmt {
                paths,
                stdin,
                stdin_path,
                check,
            } => fmt_command(paths, stdin, stdin_path, check).map(|()| 0),
            Command::Lint {
                paths,
                schema,
                check_down,
                format,
                json,
                stdin,
                stdin_path,
            } => lint_command(paths, schema, check_down, format, json, stdin, stdin_path),
        };
    }
    let path = cli.database.unwrap_or_else(|| PathBuf::from(":memory:"));
    let mut db = if path.to_str() == Some(":memory:") {
        Database::memory()
    } else {
        Database::open(path, cli.format)?
    };
    if let Some(sql) = cli.execute {
        return execute(&mut db, &sql, cli.json).map(|()| 0);
    }
    let interactive = io::stdin().is_terminal();
    let mut pending = String::new();
    let stdin = io::stdin();
    let mut input = stdin.lock();
    loop {
        if interactive {
            print!(
                "{}",
                if pending.is_empty() {
                    "boxdb> "
                } else {
                    "   ...> "
                }
            );
            io::stdout().flush().map_err(Error::from)?;
        }
        let mut line = String::new();
        if input.read_line(&mut line).map_err(Error::from)? == 0 {
            break;
        }
        if pending.is_empty() && line.trim_start().starts_with('.') {
            match line.trim() {
                ".quit" | ".exit" => break,
                ".help" => println!(
                    ".tables  .schema  .format  .help  .quit\nTerminate SQL statements with a semicolon."
                ),
                ".format" => println!("{:?}", db.format()),
                ".tables" => execute(
                    &mut db,
                    "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT GLOB '__boxdb_*' AND name NOT LIKE 'sqlite_%' ORDER BY name",
                    cli.json,
                )?,
                ".schema" => execute(
                    &mut db,
                    "SELECT sql FROM sqlite_schema ORDER BY type,name",
                    cli.json,
                )?,
                _ if interactive => eprintln!("unknown command; use .help"),
                _ => return Err(Error::new("unknown shell command".into())),
            }
            continue;
        }
        pending.push_str(&line);
        if complete(&pending) {
            if let Err(e) = execute(&mut db, &pending, cli.json) {
                if interactive {
                    eprintln!("boxdb: {e}");
                } else {
                    return Err(e);
                }
            }
            pending.clear();
        }
    }
    if !pending.trim().is_empty() {
        execute(&mut db, &pending, cli.json)?;
    }
    Ok(0)
}

fn lint_command(
    paths: Vec<PathBuf>,
    schema: Option<PathBuf>,
    check_down: bool,
    format: Format,
    json: bool,
    stdin: bool,
    stdin_path: Option<PathBuf>,
) -> Result<i32> {
    let options = boxdb::lint::LintOptions {
        schema,
        format,
        check_down,
    };
    let report = if stdin {
        let mut input = String::new();
        io::stdin().lock().read_to_string(&mut input)?;
        let label = stdin_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<stdin>".into());
        boxdb::lint::lint_sql_named(&input, &label, &options)?
    } else if paths.is_empty() {
        return Err(Error::new("provide one or more paths or --stdin".into()));
    } else {
        boxdb::lint::lint_paths(&paths, &options)?
    };

    if json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        for diag in &report.diagnostics {
            let location = match (&diag.path, diag.line, diag.column) {
                (Some(path), Some(line), Some(col)) => format!("{path}:{line}:{col}: "),
                (Some(path), Some(line), None) => format!("{path}:{line}: "),
                (Some(path), None, _) => format!("{path}: "),
                (None, Some(line), Some(col)) => format!("{line}:{col}: "),
                (None, Some(line), None) => format!("{line}: "),
                (None, None, _) => String::new(),
            };
            println!(
                "{location}{}[{}]: {}",
                diag.severity, diag.rule, diag.message
            );
            if let Some(suggestion) = &diag.suggestion {
                println!("  suggestion: {suggestion}");
            }
        }
    }

    Ok(i32::from(report.has_errors()))
}
fn fmt_command(
    paths: Vec<PathBuf>,
    stdin: bool,
    stdin_path: Option<PathBuf>,
    check: bool,
) -> Result<()> {
    if stdin {
        let mut input = String::new();
        io::stdin().lock().read_to_string(&mut input)?;
        let label = stdin_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<stdin>".into());
        let formatted =
            boxdb::fmt::format_sql(&input).map_err(|error| error.with_context(&label))?;
        if check {
            if formatted != input {
                eprintln!("{label}");
                return Err(Error::new("SQL input is not formatted".into()));
            }
            return Ok(());
        }
        io::stdout().lock().write_all(formatted.as_bytes())?;
        return Ok(());
    }
    if paths.is_empty() {
        return Err(Error::new("provide one or more paths or --stdin".into()));
    }
    let files = collect_sql_files(&paths)?;
    let mut unformatted = Vec::new();
    let mut had_error = false;
    for path in files {
        let original = fs::read_to_string(&path)?;
        let formatted = match boxdb::fmt::format_sql(&original) {
            Ok(sql) => sql,
            Err(error) => {
                eprintln!("boxdb: {}", error.with_context(path.display()));
                had_error = true;
                continue;
            }
        };
        if formatted != original {
            if check {
                unformatted.push(path);
            } else {
                fs::write(&path, formatted)?;
            }
        }
    }
    if had_error {
        return Err(Error::new("failed to format one or more SQL files".into()));
    }
    if !unformatted.is_empty() {
        for path in &unformatted {
            eprintln!("{}", path.display());
        }
        return Err(Error::new(format!(
            "{} SQL file(s) need formatting",
            unformatted.len()
        )));
    }
    Ok(())
}

fn collect_sql_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in paths {
        if !path.exists() {
            return Err(Error::new(format!("path not found: {}", path.display())));
        }
        if path.is_file() {
            files.push(path.clone());
        } else if path.is_dir() {
            collect_sql_dir(path, &mut files)?;
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn collect_sql_dir(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            if matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some(".git" | "node_modules" | "target")
            ) {
                continue;
            }
            collect_sql_dir(&path, out)?;
        } else if path.is_file() && path.extension().is_some_and(|ext| ext == "sql") {
            out.push(path);
        }
    }
    Ok(())
}

fn print_recovery(report: &boxdb::RecoveryReport, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(report)?);
    } else {
        println!(
            "Recovered {} rows; output: {:?}; loss possible: {}",
            report.recovered_rows, report.output.status, report.loss_possible
        );
        for warning in &report.warnings {
            println!("{warning}");
        }
        if let Some(path) = &report.rejected_path {
            println!("Rejected fragments: {}", path.display());
        }
        for issue in &report.output.issues {
            println!("{}: {}", issue.code, issue.message);
        }
    }
    if report.output.status != CheckStatus::Valid || !report.output.complete {
        return Err(Error::new(
            "recovered output requires further repair; inspect the report".into(),
        ));
    }
    Ok(())
}
fn complete(sql: &str) -> bool {
    let Ok(sql) = std::ffi::CString::new(sql) else {
        return false;
    };
    // SAFETY: CString remains alive and provides a NUL-terminated SQL string.
    unsafe { rusqlite::ffi::sqlite3_complete(sql.as_ptr()) != 0 }
}
fn execute(db: &mut Database, sql: &str, json: bool) -> Result<()> {
    for result in db.execute(sql)? {
        print_result(&result, json)?;
    }
    Ok(())
}
fn print_result(result: &QueryResult, json: bool) -> Result<()> {
    if result.columns.is_empty() {
        return Ok(());
    }
    if json {
        println!("{}", serde_json::to_string(result).map_err(Error::from)?);
    } else {
        println!("{}", result.columns.join("\t"));
        for row in &result.rows {
            println!(
                "{}",
                row.iter()
                    .map(|v| v
                        .to_string()
                        .replace('\\', "\\\\")
                        .replace('\t', "\\t")
                        .replace('\n', "\\n"))
                    .collect::<Vec<_>>()
                    .join("\t")
            );
        }
    }
    Ok(())
}
