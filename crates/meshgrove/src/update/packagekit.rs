//! A .deb or .rpm goes to the system's package manager through PackageKit, the service Discover,
//! GNOME Software and Ubuntu's App Center install with. The system asks for the administrator's
//! password in its own window (polkit); Meshgrove never sees it.
//!
//! On the system bus: `CreateTransaction`, then on the transaction `SetHints(["interactive=true",
//! …])` (without it polkit may not ask, and the answer is "not authorized" at once) and
//! `InstallFiles(0, [path])`. The flags stay 0: with ONLY_TRUSTED the apt and dnf5 backends refuse
//! every local package, and a downloaded one is never "trusted". The service reads the file as
//! root when it installs, so it stays where it is until `Finished`. PackageKit checks no signature
//! of a local package: the SHA-256 against the release's `SHA256SUMS.txt` comes first
//! (`install.rs`).
//!
//! Without PackageKit (a minimal system, ostree-based Fedora where it never starts, a future
//! PackageKit that only speaks `org.freedesktop.packagekit1`), the update window shows the command
//! as before.

use std::path::Path;

use super::net::Progress;

/// What the update fails with when the system did not allow the installation: the password
/// window was closed or the password refused. Nothing changed, and the button may try again.
pub const DECLINED: &str = "the package manager was not allowed to install";

/// PackageKit's error code "not authorized" (`PK_ERROR_ENUM_NOT_AUTHORIZED`).
#[cfg(any(target_os = "linux", test))]
const NOT_AUTHORIZED: u32 = 48;
/// `Finished`'s exit codes (`PkExitEnum`).
#[cfg(any(target_os = "linux", test))]
const EXIT_SUCCESS: u32 = 1;
#[cfg(any(target_os = "linux", test))]
const EXIT_CANCELLED: u32 = 3;

/// The hints a transaction gets: interactive, so polkit may ask for the password, and the
/// user's language for the service's messages.
#[cfg(any(target_os = "linux", test))]
fn hints(locale: Option<&str>) -> Vec<String> {
    let locale = locale.map(str::trim).filter(|l| !l.is_empty()).unwrap_or("C");
    vec!["interactive=true".to_owned(), format!("locale={locale}")]
}

/// The user's language as the environment says it (`LC_ALL`, `LC_MESSAGES`, `LANG`).
#[cfg(target_os = "linux")]
fn locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty())
}

/// What a transaction that ended with `exit` after the `errors` it reported means.
#[cfg(any(target_os = "linux", test))]
fn outcome(exit: u32, errors: &[(u32, String)]) -> Result<(), String> {
    if exit == EXIT_SUCCESS && errors.is_empty() {
        return Ok(());
    }
    if exit == EXIT_CANCELLED || errors.iter().any(|(code, _)| *code == NOT_AUTHORIZED) {
        return Err(DECLINED.to_owned());
    }
    match errors.last() {
        Some((_, details)) if !details.trim().is_empty() => Err(details.trim().to_owned()),
        _ => Err(format!("the package manager stopped (exit code {exit})")),
    }
}

#[cfg(target_os = "linux")]
mod bus {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use zbus::blocking::{Connection, MessageIterator, Proxy, fdo::DBusProxy, proxy::Builder};
    use zbus::proxy::CacheProperties;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue};

    use super::super::net::{Progress, Stage};

    const SERVICE: &str = "org.freedesktop.PackageKit";
    const PATH: &str = "/org/freedesktop/PackageKit";
    const TRANSACTION: &str = "org.freedesktop.PackageKit.Transaction";
    const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
    /// How long Meshgrove waits for the package manager at most (the password window included).
    const WAIT: Duration = Duration::from_secs(15 * 60);

    /// Whether PackageKit is there: running, or started by the bus when asked. Asking this does not
    /// start it.
    pub fn present() -> bool {
        let found = || -> zbus::Result<bool> {
            let conn = Connection::system()?;
            let bus = DBusProxy::new(&conn)?;
            let name = SERVICE.try_into()?;
            Ok(bus.name_has_owner(name)? || bus.list_activatable_names()?.iter().any(|n| n.as_str() == SERVICE))
        };
        found().unwrap_or_else(|e| {
            log::info!("update: no PackageKit ({e})");
            false
        })
    }

    fn proxy<'a>(conn: &Connection, path: &'a str, interface: &'a str) -> zbus::Result<Proxy<'a>> {
        Builder::new(conn)
            .destination(SERVICE)?
            .path(path)?
            .interface(interface)?
            .cache_properties(CacheProperties::No)
            .build()
    }

    /// What the transaction tells while it runs.
    enum Heard {
        Error(u32, String),
        Percentage(u32),
        Finished(u32),
    }

    /// Installs the package at `path`, whose type is one of `mime_types`, and waits until the
    /// package manager is done.
    pub fn install(path: &Path, mime_types: &[&str], progress: &Progress) -> Result<(), String> {
        let file = path.to_str().ok_or("the package's path is not UTF-8")?;
        let conn = Connection::system().map_err(|e| format!("system bus: {e}"))?;
        let pk = proxy(&conn, PATH, SERVICE).map_err(|e| e.to_string())?;
        let known: Vec<String> = pk.get_property("MimeTypes").map_err(|e| format!("PackageKit: {e}"))?;
        if !mime_types.iter().any(|m| known.iter().any(|k| k == m)) {
            return Err(format!("PackageKit cannot install {} here", mime_types.join(" / ")));
        }
        let transaction: OwnedObjectPath = pk.call("CreateTransaction", &()).map_err(|e| format!("PackageKit: {e}"))?;
        // Listen before anything starts: the transaction's own signals and its property changes.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(transaction.as_str())
            .map_err(|e| e.to_string())?
            .build();
        let messages = MessageIterator::for_match_rule(rule, &conn, Some(256)).map_err(|e| e.to_string())?;
        let (tx, rx) = crossbeam_channel::unbounded();
        std::thread::Builder::new()
            .name("update-packagekit".into())
            .spawn(move || listen(messages, &tx))
            .map_err(|e| e.to_string())?;
        let t = proxy(&conn, transaction.as_str(), TRANSACTION).map_err(|e| e.to_string())?;
        t.call::<_, _, ()>("SetHints", &(super::hints(super::locale().as_deref()),))
            .map_err(|e| format!("PackageKit: {e}"))?;
        progress.enter(Stage::PackageManager);
        t.call::<_, _, ()>("InstallFiles", &(0u64, vec![file])).map_err(|e| format!("PackageKit: {e}"))?;
        let deadline = Instant::now() + WAIT;
        let mut errors = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(Heard::Error(code, details)) => {
                    log::warn!("update: PackageKit error {code}: {details}");
                    errors.push((code, details));
                }
                Ok(Heard::Percentage(p)) if p <= 100 => {
                    progress.total.store(100, Ordering::Relaxed);
                    progress.done.store(u64::from(p), Ordering::Relaxed);
                }
                // 101: not known.
                Ok(Heard::Percentage(_)) => progress.total.store(0, Ordering::Relaxed),
                Ok(Heard::Finished(exit)) => return super::outcome(exit, &errors),
                Err(_) => {
                    let _ = t.call::<_, _, ()>("Cancel", &());
                    return Err("the package manager did not finish in 15 minutes".to_owned());
                }
            }
        }
    }

    /// Passes on what the transaction says until it is finished or gone.
    fn listen(messages: MessageIterator, tx: &crossbeam_channel::Sender<Heard>) {
        for message in messages {
            let Ok(message) = message else { return };
            let header = message.header();
            let (Some(interface), Some(member)) = (header.interface(), header.member()) else { continue };
            let body = message.body();
            let heard = match (interface.as_str(), member.as_str()) {
                (TRANSACTION, "ErrorCode") => body.deserialize::<(u32, String)>().ok().map(|(c, d)| Heard::Error(c, d)),
                (TRANSACTION, "Finished") => {
                    body.deserialize::<(u32, u32)>().ok().map(|(exit, _)| Heard::Finished(exit))
                }
                (TRANSACTION, "Destroy") => return,
                (PROPERTIES, "PropertiesChanged") => body
                    .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                    .ok()
                    .and_then(|(_, changed, _)| changed.get("Percentage").and_then(|v| u32::try_from(v).ok()))
                    .map(Heard::Percentage),
                _ => None,
            };
            let Some(heard) = heard else { continue };
            let finished = matches!(heard, Heard::Finished(_));
            if tx.send(heard).is_err() || finished {
                return;
            }
        }
    }
}

/// Whether PackageKit is there to install a package (never outside Linux).
pub fn present() -> bool {
    #[cfg(target_os = "linux")]
    return bus::present();
    #[cfg(not(target_os = "linux"))]
    false
}

/// Has the package manager install the package at `path` (a `.deb` or `.rpm` of one of
/// `mime_types`) and waits until it is done.
pub fn install(path: &Path, mime_types: &[&str], progress: &Progress) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    return bus::install(path, mime_types, progress);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, mime_types, progress);
        Err("PackageKit is a Linux service".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_transaction_may_ask_for_the_password_in_the_users_language() {
        assert_eq!(hints(Some("de_DE.UTF-8")), ["interactive=true", "locale=de_DE.UTF-8"]);
        assert_eq!(hints(None), ["interactive=true", "locale=C"]);
        assert_eq!(hints(Some(" ")), ["interactive=true", "locale=C"]);
    }

    #[test]
    fn what_a_finished_transaction_means() {
        assert_eq!(outcome(EXIT_SUCCESS, &[]), Ok(()));
        // The password window closed or the password refused: nothing changed, try again.
        assert_eq!(outcome(2, &[(NOT_AUTHORIZED, "Failed to obtain authentication.".into())]), Err(DECLINED.into()));
        assert_eq!(outcome(EXIT_CANCELLED, &[]), Err(DECLINED.into()));
        // The service's own words otherwise.
        assert_eq!(
            outcome(2, &[(13, "  Dependency resolution failed: libfoo  ".into())]),
            Err("Dependency resolution failed: libfoo".into())
        );
        assert!(outcome(2, &[]).unwrap_err().contains("exit code 2"));
        // An error before a "success" is still an error.
        assert!(outcome(EXIT_SUCCESS, &[(26, "cannot get lock".into())]).is_err());
    }

    /// The real thing, for a container or a test machine: `MESHGROVE_PK_TEST_PACKAGE=<.deb or
    /// .rpm>` is installed through PackageKit on the system bus (as root without a password
    /// window, otherwise polkit asks).
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "installs a package on this system"]
    fn installs_a_package_through_packagekit() {
        let package = std::env::var_os("MESHGROVE_PK_TEST_PACKAGE").expect("MESHGROVE_PK_TEST_PACKAGE");
        let package = std::path::PathBuf::from(package);
        let mime: &[&str] = match package.extension().and_then(|e| e.to_str()) {
            Some("deb") => &["application/vnd.debian.binary-package", "application/x-deb"],
            _ => &["application/x-rpm", "application/x-redhat-package-manager"],
        };
        assert!(present(), "PackageKit is there");
        let progress = Progress::default();
        assert_eq!(install(&package, mime, &progress), Ok(()));
    }
}
