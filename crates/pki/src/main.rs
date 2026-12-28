use alan_pki::{INTERMEDIATE, ROOT_CERT, ROOT_KEY, SERVER};
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use time::OffsetDateTime;

/// Certificate authority for names under .alan
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the root and the intermediate in a folder
    Init { dir: PathBuf },
    /// Create a new intermediate from the root key
    Intermediate {
        #[arg(long)]
        dir: PathBuf,
        /// Default: root.key in the folder
        #[arg(long)]
        root_key: Option<PathBuf>,
    },
    /// Issue a server certificate for 90 days
    Issue {
        #[arg(long)]
        dir: PathBuf,
        /// A name under .alan; may be repeated
        #[arg(long = "name", required = true)]
        names: Vec<String>,
        /// Folder for server.pem
        #[arg(long)]
        out: PathBuf,
    },
    /// Reissue what a list file names and has less than 30 days left
    RenewAll {
        #[arg(long)]
        dir: PathBuf,
        /// Lines of the form: name[, name...] = folder
        #[arg(long)]
        list: PathBuf,
    },
    /// Show the certificates in folders or files
    Show {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
}

fn main() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    match Args::parse().command {
        Command::Init { dir } => {
            alan_pki::init(&dir, now)?;
            println!(
                "Created {}, {ROOT_KEY} and {INTERMEDIATE} in {}.",
                ROOT_CERT,
                dir.display()
            );
            println!(
                "Now move {} to your password manager and delete it here.",
                dir.join(ROOT_KEY).display()
            );
        }
        Command::Intermediate { dir, root_key } => {
            let root_key = root_key.unwrap_or_else(|| dir.join(ROOT_KEY));
            alan_pki::renew_intermediate(&dir, &root_key, now)?;
            println!(
                "New intermediate in {}. Run renew-all next.",
                dir.join(INTERMEDIATE).display()
            );
            println!("Delete the root key from this PC again: {}", root_key.display());
        }
        Command::Issue { dir, names, out } => {
            let ca = alan_pki::load_intermediate(&dir, now)?;
            let until = alan_pki::issue(&ca, &names, &out, now)?;
            println!(
                "{}: {}, valid until {}",
                out.join(SERVER).display(),
                names.join(", "),
                until.date()
            );
            warn_about_intermediate(&ca, now)?;
        }
        Command::RenewAll { dir, list } => renew_all(&dir, &list, now)?,
        Command::Show { paths } => {
            for path in paths {
                show(&path, now)?;
            }
        }
    }
    Ok(())
}

fn renew_all(dir: &Path, list: &Path, now: OffsetDateTime) -> Result<()> {
    let entries = alan_pki::read_list(list)?;
    let ca = alan_pki::load_intermediate(dir, now)?;
    let (mut changed, mut failed) = (0, 0);
    for entry in &entries {
        let file = entry.out.join(SERVER);
        let result = alan_pki::due(&ca, entry, now).and_then(|reason| match reason {
            Some(reason) => Ok(Some((
                reason,
                alan_pki::issue(&ca, &entry.names, &entry.out, now)?,
            ))),
            None => Ok(None),
        });
        match result {
            Ok(None) => {}
            Ok(Some((reason, until))) => {
                changed += 1;
                let names = entry.names.join(", ");
                println!(
                    "changed {}: {names}, valid until {} ({reason})",
                    file.display(),
                    until.date()
                );
            }
            Err(error) => {
                failed += 1;
                eprintln!("failed {}: {error:#}", file.display());
            }
        }
    }
    println!(
        "{changed} changed, {} unchanged, {failed} failed",
        entries.len() - changed - failed
    );
    warn_about_intermediate(&ca, now)?;
    ensure!(failed == 0, "{failed} certificates were not renewed");
    Ok(())
}

fn warn_about_intermediate(ca: &alan_pki::Authority, now: OffsetDateTime) -> Result<()> {
    let days = (ca.cert.not_after()? - now).whole_days();
    if days < 120 {
        println!("The intermediate ends in {days} days: get the root key and run `alan-pki intermediate`.");
    }
    Ok(())
}

fn show(path: &Path, now: OffsetDateTime) -> Result<()> {
    if !path.is_dir() {
        return show_file(path, now);
    }
    let files: Vec<PathBuf> = [ROOT_CERT, INTERMEDIATE, SERVER]
        .iter()
        .map(|f| path.join(f))
        .filter(|f| f.exists())
        .collect();
    ensure!(!files.is_empty(), "no certificates in {}", path.display());
    for file in files {
        show_file(&file, now)?;
    }
    if path.join(ROOT_KEY).exists() {
        println!(
            "The root key is still here. Move {} to your password manager.",
            path.join(ROOT_KEY).display()
        );
    }
    Ok(())
}

fn show_file(path: &Path, now: OffsetDateTime) -> Result<()> {
    println!("{}", path.display());
    for cert in alan_pki::read(path)?.certs {
        let x509 = cert.x509()?;
        let until = cert.not_after()?;
        println!("  {}", x509.subject());
        if x509.is_ca() {
            let domains = cert.permitted_domains()?;
            let domains = if domains.is_empty() {
                "NO LIMIT".into()
            } else {
                domains.join(", ")
            };
            println!("    may issue for names under: {domains}");
        } else {
            println!("    names    {}", cert.names()?.join(", "));
        }
        println!(
            "    until    {} ({} days)",
            until.date(),
            (until - now).whole_days()
        );
        println!("    serial   {}", x509.raw_serial_as_string());
        println!("    sha-256  {}", cert.fingerprint());
    }
    Ok(())
}
