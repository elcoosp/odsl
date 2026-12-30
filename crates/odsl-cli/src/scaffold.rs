//! Project scaffolding: `odsl init`, `odsl new` and `odsl pull`.

use crate::project::{io_err, new_runtime};
use odsl_core::Target;
use odsl_core::errors::OdslError;
use odsl_core::lockfile::Lockfile;
use odsl_migrator::write_lockfile;
use odsl_parser::parse;

/// The starter template scaffolded by `odsl init` (single model).
const INIT_TEMPLATE: &str = "# ODSL schema\n# Run `odsl build` to generate backend code.\n\nUser\n  id uuid -pk\n  email string -uniq\n  created_at datetime -tz\n";

/// The starter template scaffolded by `odsl new`: two models joined by a
/// foreign key (one direction only — REQ-FUNC-006 rejects cycles), exercising
/// PK, unique, timestamps, referential action and nullability.
const NEW_TEMPLATE: &str = "\
# ODSL schema
# Run `odsl build` to generate backend code, `odsl migrate plan` to diff
# against odsl.lock.

User
  id uuid -pk
  email string -uniq
  created_at datetime -tz
  updated_at datetime -tz

Post
  id uuid -pk
  author User.id -ondelete setnull
  title string
  body string -null
  created_at datetime -tz
  updated_at datetime -tz
";

/// The `.gitignore` written into a freshly scaffolded project.
const NEW_GITIGNORE: &str = "# Generated code (odsl build --out)\n/src/generated\n";

pub fn cmd_init(path: &std::path::Path) -> Result<(), OdslError> {
    if path.exists() {
        return Err(io_err(format!("{} already exists", path.display())));
    }
    let skeleton = INIT_TEMPLATE;
    std::fs::write(path, skeleton)?;
    // Seed an empty lockfile so the first build has a stable baseline.
    let lock = path.with_file_name("odsl.lock");
    let ast = parse(skeleton)?;
    odsl_core::Validator::validate(&ast, Some(Target::SeaOrmSqlite))?;
    write_lockfile(&lock, &Lockfile::from_ast(&ast))?;
    tracing::info!(schema = %path.display(), lock = %lock.display(), "initialized project");
    println!("created {} and {}", path.display(), lock.display());
    Ok(())
}

/// Scaffold a new project directory (`odsl new <name>`): `<name>/` gets the
/// starter `schema.odsl` template, the matching deterministic `odsl.lock`
/// baseline (in sync on day one) and a `.gitignore` for generated code
/// (roadmap Phase 3.x "odsl new templates").
pub fn cmd_new(name: &str) -> Result<(), OdslError> {
    let dir = std::path::Path::new(name);
    if dir.exists() {
        return Err(io_err(format!("{} already exists", dir.display())));
    }
    std::fs::create_dir_all(dir)?;
    let schema = dir.join(odsl_core::SCHEMA_FILE);
    std::fs::write(&schema, NEW_TEMPLATE)?;
    let ast = parse(NEW_TEMPLATE)?;
    odsl_core::Validator::validate(&ast, Some(Target::SeaOrmSqlite))?;
    write_lockfile(&dir.join(odsl_core::LOCKFILE), &Lockfile::from_ast(&ast))?;
    std::fs::write(dir.join(".gitignore"), NEW_GITIGNORE)?;
    tracing::info!(dir = %dir.display(), "scaffolded new project");
    println!("created project {name}: schema.odsl, odsl.lock, .gitignore");
    Ok(())
}

/// Reverse-engineer a live database (via `--db-url`) into an ODSL schema file.
pub fn cmd_pull(db_url: &str, out: &std::path::Path) -> Result<(), OdslError> {
    use odsl_adapter::introspect::introspect_to_odsl;
    let rt = new_runtime()?;
    let odsl = rt
        .block_on(introspect_to_odsl(db_url))
        .map_err(|e| io_err(format!("introspecting {db_url}: {e}")))?;
    std::fs::write(out, &odsl).map_err(|e| io_err(format!("writing {}: {e}", out.display())))?;
    println!("wrote {}", out.display());
    Ok(())
}
