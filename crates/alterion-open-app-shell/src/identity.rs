//! Who the application is.
//!
//! Every Alterion application is the same shell around a different editor, and
//! almost everything the shell says or writes depends on which application it
//! is: the title bar, the About page, the folder settings live in, the
//! keyring entry the account is kept under, the OAuth client, the link scheme
//! a handoff uses, where updates come from. Each application describes itself
//! once, in one [`AppIdentity`], and hands it to [`init`] first thing in
//! `main`. Nothing in the shell spells an application's name, so a copied
//! module can no longer carry the wrong one (Open Docs once shipped Open
//! Project's `aop://` scheme for exactly that reason).

use std::sync::OnceLock;

use gpui::Window;

/// One kind of file the application works with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentType {
    /// The ending, without the dot: `xlsx`.
    pub ext: &'static str,
    /// What a person calls it: "Excel Workbook".
    pub label: &'static str,
    /// The media type, for desktop integration.
    pub mime: &'static str,
    /// Whether the application opens it.
    pub opens: bool,
    /// Whether the application writes it.
    pub saves: bool,
}

/// The drawing on the launcher's side panel: painted at `(x, y)` scaled by
/// `scale` from a picture `native` pixels across and down.
#[derive(Clone, Copy)]
pub struct LauncherArt {
    pub native: (f32, f32),
    pub paint: fn(x: f32, y: f32, scale: f32, window: &mut Window),
}

impl std::fmt::Debug for LauncherArt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LauncherArt").field("native", &self.native).finish_non_exhaustive()
    }
}

/// Everything the shell needs to know about the application it is running.
#[derive(Debug, Clone, Copy)]
pub struct AppIdentity {
    /// The product name: title bar, welcome, About, the OAuth page, the log's
    /// first line, the Windows settings folder and the keyring entry.
    pub name: &'static str,
    /// The short name, for the backstage header and the About page.
    pub short: &'static str,
    /// The machine name: the config folder on Unix, the OAuth client id, the
    /// binary and package a release ships as, and the seal's info strings.
    pub slug: &'static str,
    /// The application's own environment variables start with this and an
    /// underscore (`AOS_READY_FILE`). Shared ones start with `ALTERION_`.
    pub env_prefix: &'static str,
    /// The link scheme handoffs and share links use, without `://`.
    pub url_scheme: &'static str,
    /// Where the Windows token store keeps the account, under `HKCU`.
    pub registry_key: &'static str,
    /// The project on GitLab releases are published from.
    pub gitlab_path: &'static str,
    /// Its numeric id. `None` until the project exists, and then nothing is
    /// asked of anybody: an update check without an id is switched off.
    pub gitlab_project_id: Option<u64>,
    /// Ask GitLab by `gitlab_path` when there is no numeric id. Only for an
    /// application whose project already exists at that path: Open Project's
    /// releases have always been found this way. `false` keeps a project with
    /// no id switched off.
    pub gitlab_by_path: bool,
    /// A read-only mirror the release page may point at instead.
    pub github_mirror: Option<&'static str>,
    /// The kinds of file the application works with, the one it saves by
    /// default first.
    pub documents: &'static [DocumentType],
    /// The application's one colour of its own, as `0xRRGGBB`: the launcher's
    /// accent. The rest of the palette is shared.
    pub accent: u32,
    /// The drawing on the launcher's side panel.
    pub launcher_art: LauncherArt,
    /// The paragraph that opens the support page of the welcome: what the
    /// application is, and that it stays free.
    pub welcome: &'static str,
    /// The running version, `env!("CARGO_PKG_VERSION")` of the application
    /// crate. The shell's own version would be the wrong answer everywhere.
    pub version: &'static str,
    /// The application's CHANGELOG.md, for the patch notes after an update.
    pub changelog: &'static str,
}

static IDENTITY: OnceLock<&'static AppIdentity> = OnceLock::new();

/// Name the application. Called once, first thing in `main`, before anything
/// in the shell runs. A second call with a different identity is a bug and
/// panics rather than leaving half the shell answering to each.
pub fn init(identity: &'static AppIdentity) {
    let set = IDENTITY.get_or_init(|| identity);
    assert!(
        std::ptr::eq(*set, identity),
        "the application was named twice: {} and then {}",
        set.name,
        identity.name
    );
}

/// The application this is.
///
/// Panics when [`init`] was never called, which is a wiring mistake found the
/// first time the application starts, not something a user can cause.
pub fn get() -> &'static AppIdentity {
    #[cfg(test)]
    if IDENTITY.get().is_none() {
        init(&testing::IDENTITY);
    }
    IDENTITY.get().expect("alterion_shell::identity::init was not called before the shell was used")
}

/// An environment variable, by its shared name.
///
/// `ALTERION_<name>` first. The names each application read before the shell
/// existed (`AOP_LOG_VERBOSE` in all three, for one) are still honoured for
/// one release, along with the application's own prefix, so nobody's scripts
/// stop working the day they update.
pub fn env_var(name: &str) -> Option<String> {
    let legacy = ["AOP", "AOD", "AOS"];
    let own = IDENTITY.get().map(|identity| identity.env_prefix);
    std::iter::once("ALTERION")
        .chain(own)
        .chain(legacy)
        .find_map(|prefix| std::env::var(format!("{prefix}_{name}")).ok())
}

/// An identity for the shell's own tests, so they run without an application.
#[cfg(test)]
pub mod testing {
    use super::*;

    fn no_art(_: f32, _: f32, _: f32, _: &mut Window) {}

    pub static IDENTITY: AppIdentity = AppIdentity {
        name: "Alterion Open Test",
        short: "Open Test",
        slug: "alterion-open-test",
        env_prefix: "AOT",
        url_scheme: "aot",
        registry_key: r"Software\Alterion\Open Test",
        gitlab_path: "alterion-software/alterion-open-test",
        gitlab_project_id: None,
        gitlab_by_path: false,
        github_mirror: None,
        documents: &[DocumentType { ext: "test", label: "Test file", mime: "application/x-test", opens: true, saves: true }],
        accent: 0x81b5b5,
        launcher_art: LauncherArt { native: (320.0, 260.0), paint: no_art },
        welcome: "Alterion Open Test is free.",
        version: "1.0.0-beta",
        changelog: "# Changelog\n\n## 1.0.0-beta\n\n### Sharing a plan\n\n- **A log inside the plan.** Every edit.\n\n## 0.1.0-beta\n\n- Earlier.\n",
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tests_run_as_the_test_application() {
        assert_eq!(get().slug, "alterion-open-test");
    }
}
