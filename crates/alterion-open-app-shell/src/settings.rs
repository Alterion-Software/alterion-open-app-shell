//! Settings that outlive a session, in a file a person can read and edit.
//!
//! The format is plain `key = value` under `[section]` headers, so it can be
//! read and corrected in any editor without the application. Anything
//! unrecognised is left alone rather than treated as an error: a settings file
//! from a newer build should not stop an older one from starting.
//!
//! The shell owns the file and the settings every application has
//! ([`CoreSettings`]: who you are, the theme, the account, the licence,
//! updates, recent fonts). An application adds its own sections in the middle
//! and its keyboard section at the end, through [`CoreSettings::to_text`],
//! and reads its own keys from the same [`Values`].

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::theme::ThemeChoice;

/// The folder this application keeps everything of its own in.
///
/// One answer, because there were six and every one of them was Unix only:
/// `XDG_CONFIG_HOME`, or `HOME/.config`. Windows sets neither, so all six
/// returned `None` there and the settings, the recent list, the added
/// dictionary words, the crash recovery snapshots and the port file the
/// single instance check depends on were silently never written. Nothing
/// failed; everything simply forgot itself on every launch.
///
/// `APPDATA` is where Windows keeps exactly this kind of file, and it roams
/// with the account. The Unix answer is unchanged, so nobody's existing
/// settings move.
pub fn config_root() -> Option<PathBuf> {
    let identity = crate::identity::get();
    resolve_config_root(
        cfg!(windows),
        Folders { windows: identity.name, unix: identity.slug },
        |name| std::env::var_os(name).map(PathBuf::from),
        home_dir(),
    )
}

/// What the config folder is called: the product name under `APPDATA`, the
/// slug under `XDG_CONFIG_HOME`.
#[derive(Clone, Copy)]
struct Folders {
    windows: &'static str,
    unix: &'static str,
}

/// The decision behind [`config_root`], with the platform and the environment
/// handed in.
///
/// Separated so it can be tested at all. `cfg!(windows)` is a constant on any
/// one machine, so the branch that broke every Windows install could not be
/// exercised from the machine it was written on, which is exactly how it
/// shipped. Passing both in means both answers are checked everywhere.
fn resolve_config_root(
    windows: bool,
    folders: Folders,
    var: impl Fn(&str) -> Option<PathBuf>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    let present = |name: &str| var(name).filter(|path| !path.as_os_str().is_empty());

    if windows {
        if let Some(appdata) = present("APPDATA") {
            return Some(appdata.join(folders.windows));
        }
        // Last resort, and better than forgetting everything: the usual place
        // beside the profile rather than nowhere at all.
        return home.map(|home| home.join("AppData").join("Roaming").join(folders.windows));
    }
    let base = present("XDG_CONFIG_HOME").or_else(|| home.map(|home| home.join(".config")))?;
    Some(base.join(folders.unix))
}

/// The user's home folder: `HOME` on Unix, `USERPROFILE` on Windows, each
/// falling back to the other, then `HOMEDRIVE` and `HOMEPATH`.
pub fn home_dir() -> Option<PathBuf> {
    // The browser's disk has one user, and this is their folder.
    #[cfg(target_family = "wasm")]
    return Some(PathBuf::from(alterion_fs::WEB_HOME));
    #[cfg_attr(target_family = "wasm", allow(unreachable_code))]
    let names: &[&str] = if cfg!(windows) { &["USERPROFILE", "HOME"] } else { &["HOME", "USERPROFILE"] };
    for name in names {
        if let Some(value) = std::env::var_os(name) {
            let path = PathBuf::from(value);
            if !path.as_os_str().is_empty() {
                return Some(path);
            }
        }
    }
    match (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
        (Some(drive), Some(rest)) => {
            let mut path = drive;
            path.push(rest);
            Some(PathBuf::from(path))
        }
        _ => None,
    }
}

/// Where the settings file lives.
pub fn path() -> Option<PathBuf> {
    config_root().map(|dir| dir.join("config.cfg"))
}

/// In the browser the settings file is one entry in the page's local
/// storage, named for the application.
#[cfg(target_family = "wasm")]
fn settings_key() -> String {
    format!("{}/config.cfg", crate::identity::get().name)
}

/// The file's text, if there is one.
pub fn read_file() -> Option<String> {
    #[cfg(target_family = "wasm")]
    return crate::web::storage_get(&settings_key());
    #[cfg(not(target_family = "wasm"))]
    return alterion_fs::read_to_string(path()?).ok();
}

/// Write the file.
///
/// Quiet on failure: this is called whenever a preference changes, and a
/// dialog about an unwritable config directory in the middle of choosing a
/// theme would be worse than the setting not sticking.
#[cfg_attr(target_family = "wasm", allow(unreachable_code))]
pub fn write_file(text: &str) {
    #[cfg(target_family = "wasm")]
    {
        crate::web::storage_set(&settings_key(), text);
        return;
    }
    let Some(path) = path() else { return };
    if let Some(parent) = path.parent()
        && alterion_fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let _ = alterion_fs::write(path, text);
}

/// Every `key = value` in a settings file, keys lower cased. Comments,
/// section headers and malformed lines are skipped rather than failing the
/// file: refusing to start over one bad line in a preferences file would be
/// a poor trade.
#[derive(Debug, Clone, Default)]
pub struct Values(BTreeMap<String, String>);

impl Values {
    pub fn parse(text: &str) -> Self {
        let mut values = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            values.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
        Values(values)
    }

    /// The value written for `key`, if any.
    pub fn text(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    /// A yes or no, in any of the spellings a person would write, or
    /// `fallback` when the key is absent.
    pub fn flag(&self, key: &str, fallback: bool) -> bool {
        self.0
            .get(key)
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "1" | "on"))
            .unwrap_or(fallback)
    }

    /// Every pair, for keys named after something open-ended (keyboard
    /// commands).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

/// The settings every application has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreSettings {
    pub user_name: String,
    pub user_initials: String,
    pub company: String,
    pub theme: ThemeChoice,

    // ---- the Alterion account ---------------------------------------------
    /// Where the identity provider lives. Everything else about it is read
    /// from its own discovery document, so somebody running their own only
    /// changes this one line.
    ///
    /// Empty until somebody fills it in, and deliberately so. The provider is
    /// self hosted and self deployable, so any address shipped here would be
    /// somebody else's server signing in everyone who never looked at the
    /// setting.
    pub idp_issuer: String,
    /// How this application identifies itself to that provider. Not a secret:
    /// a desktop application is a public client and proves itself with PKCE.
    pub idp_client_id: String,
    /// The page a person manages their own account on, at the provider. Empty
    /// means "under the issuer", which is what nearly every deployment wants.
    pub idp_account_url: String,
    /// Whether to offer signing in at all.
    pub sign_in: bool,

    // ---- the licence, and what changed ----------------------------------
    /// The version whose licence was acknowledged. Empty until somebody has,
    /// and that emptiness is the whole record: absent means show it, present
    /// means never again.
    pub licence_acknowledged: String,
    /// When that happened, as RFC 3339.
    pub licence_acknowledged_at: String,
    /// The version this copy last finished starting as. Empty on a first run,
    /// which is how a first run is told from an update.
    pub last_version: String,
    /// Whether what changed is shown after an update.
    pub patch_notes: bool,
    /// Whether the support page is offered after an update. Its own key, and
    /// deliberately so: silencing one must never silence the other.
    pub support_page: bool,
    /// Whether to look for a newer release at all. Honoured everywhere,
    /// including the check made at start up.
    pub update_check: bool,
    /// The one version somebody asked never to be offered again. A version
    /// rather than a flag, so anything newer is still offered.
    pub skip_version: String,
    /// The font families picked lately, the latest first, for the font list's
    /// Recently Used section.
    pub recent_fonts: Vec<String>,
}

impl Default for CoreSettings {
    fn default() -> Self {
        CoreSettings {
            user_name: String::new(),
            user_initials: String::new(),
            company: String::new(),
            theme: ThemeChoice::default(),
            idp_issuer: String::new(),
            idp_client_id: String::new(),
            idp_account_url: String::new(),
            // Off until somebody asks for it. Someone who never signs in
            // should never be shown a sign in button.
            sign_in: false,
            licence_acknowledged: String::new(),
            licence_acknowledged_at: String::new(),
            last_version: String::new(),
            // Both on, and both refusable.
            patch_notes: true,
            support_page: true,
            update_check: true,
            skip_version: String::new(),
            recent_fonts: Vec::new(),
        }
    }
}

impl CoreSettings {
    /// The whole file, comments and all, with the application's own sections
    /// (`app`) after the appearance section and its keyboard section
    /// (`keyboard`) at the end.
    ///
    /// The comments are the point: this is a file people are invited to edit,
    /// so it says what each section is for rather than being a bare dump.
    pub fn to_text(&self, app: &str, keyboard: &str) -> String {
        format!(
            "# {} settings\n\
             # Edited by hand is fine. Unknown keys are ignored.\n\
             \n\
             [general]\n\
             user_name = {}\n\
             user_initials = {}\n\
             company = {}\n\
             \n\
             [appearance]\n\
             # system, light or dark. system follows the desktop.\n\
             theme = {}\n\
             {}\
             \n\
             [account]\n\
             # The identity provider to sign in against. Self hosted providers\n\
             # work by changing this alone: everything else is read from its\n\
             # own discovery document. There is no default, because there is no\n\
             # address that would be right for everybody.\n\
             sign_in = {}\n\
             idp_issuer = {}\n\
             idp_client_id = {}\n\
             # Where Manage account opens. Left empty it is the issuer's own\n\
             # account page.\n\
             idp_account_url = {}\n\
             \n\
             [licence]\n\
             # Which version's licence was acknowledged, and when. Delete both\n\
             # lines to be shown it again on the next start.\n\
             acknowledged = {}\n\
             acknowledged_at = {}\n\
             \n\
             [updates]\n\
             # The version this copy last started as. What changed is shown\n\
             # when this and the running version differ, and only then.\n\
             last_version = {}\n\
             patch_notes = {}\n\
             # Whether to offer the support page after an update. Separate\n\
             # from patch_notes on purpose: turning one off leaves the other.\n\
             support_page = {}\n\
             # Whether to look for a newer release at all.\n\
             update_check = {}\n\
             # One version you chose to skip, and only that one. A release\n\
             # newer than it is still offered. Delete this line to be offered\n\
             # it again.\n\
             skip_version = {}\n\
             \n\
             [fonts]\n\
             # The families picked lately, the latest first, separated by\n\
             # commas. The font list shows them under Recently Used.\n\
             recent_fonts = {}\n\
             {}",
            crate::identity::get().name,
            self.user_name,
            self.user_initials,
            self.company,
            self.theme.label().to_ascii_lowercase(),
            app,
            self.sign_in,
            self.idp_issuer,
            self.idp_client_id,
            self.idp_account_url,
            self.licence_acknowledged,
            self.licence_acknowledged_at,
            self.last_version,
            self.patch_notes,
            self.support_page,
            self.update_check,
            self.skip_version,
            self.recent_fonts.join(", "),
            keyboard,
        )
    }

    /// Read the shared settings out of a file, keeping the defaults for
    /// anything absent or unreadable.
    pub fn read(values: &Values) -> Self {
        let mut settings = CoreSettings::default();
        if let Some(value) = values.text("user_name") {
            settings.user_name = value;
        }
        if let Some(value) = values.text("user_initials") {
            settings.user_initials = value;
        }
        if let Some(value) = values.text("company") {
            settings.company = value;
        }
        if let Some(value) = values.text("theme") {
            // Written lower case, matched however it comes back.
            let label = ThemeChoice::ORDER
                .into_iter()
                .find(|choice| choice.label().eq_ignore_ascii_case(&value));
            settings.theme = label.unwrap_or_default();
        }
        settings.sign_in = values.flag("sign_in", settings.sign_in);
        if let Some(value) = values.text("idp_issuer").filter(|v| !v.trim().is_empty()) {
            settings.idp_issuer = value;
        }
        if let Some(value) = values.text("idp_client_id").filter(|v| !v.trim().is_empty()) {
            settings.idp_client_id = value;
        }
        if let Some(value) = values.text("idp_account_url").filter(|v| !v.trim().is_empty()) {
            settings.idp_account_url = value;
        }
        // Read whole rather than filtered for emptiness: an empty
        // acknowledgement is the same as none, and writing one back empty is
        // how somebody asks to be shown the licence again.
        if let Some(value) = values.text("acknowledged") {
            settings.licence_acknowledged = value;
        }
        if let Some(value) = values.text("acknowledged_at") {
            settings.licence_acknowledged_at = value;
        }
        if let Some(value) = values.text("last_version") {
            settings.last_version = value;
        }
        settings.patch_notes = values.flag("patch_notes", settings.patch_notes);
        settings.support_page = values.flag("support_page", settings.support_page);
        settings.update_check = values.flag("update_check", settings.update_check);
        // Read whole rather than filtered for emptiness, for the same reason
        // the acknowledgement above is: an empty value is a real answer, and
        // writing one back empty is how a skip is withdrawn by hand.
        if let Some(value) = values.text("skip_version") {
            settings.skip_version = value;
        }
        if let Some(value) = values.text("recent_fonts") {
            settings.recent_fonts = recent_fonts_from(&value);
        }
        settings
    }

    /// The shared settings as the file has them now, for a run with no
    /// application state to read them from (the launcher's update step).
    pub fn load() -> Self {
        CoreSettings::read(&Values::parse(&read_file().unwrap_or_default()))
    }

    /// Forget a skip the running copy has already gone past.
    ///
    /// A skip only ever means "not this one, I am staying where I am". Once
    /// the running version is that one or later, whatever it took to get here
    /// (the installer run by hand, a package manager, a rebuild), the record
    /// describes a release nobody can be offered any more. Left alone it would
    /// sit in the file for good, be shown in Options as though it still meant
    /// something, and have to be reasoned about every time this is read.
    ///
    /// It also happens to be where a value that is not a version at all gets
    /// dropped. Comparison treats anything unparseable as equal to everything,
    /// so `skip_version = yes` typed into the file by hand would otherwise
    /// silence every release. Equal is not newer, so it is cleared here on the
    /// next start rather than quietly suppressing updates for ever.
    pub fn forget_a_spent_skip(&mut self, running: &str) {
        if !self.skip_version.is_empty() && !crate::updates::is_newer(&self.skip_version, running) {
            self.skip_version.clear();
        }
    }
}

/// Whether a release that has been found is the one that was skipped.
///
/// Equality, and deliberately nothing wider. "Skip this version" is an answer
/// about one release, not a ceiling: a person who skips `1.0.2` because it
/// broke something they rely on still wants to hear about `1.0.3`, which may
/// well be the release that fixes it. Suppressing anything at or below the
/// skipped version would turn one refusal into a permanent silence.
///
/// Compared as versions rather than as text, since `1.0.10` and `1.0.9` are
/// not ordered the way their strings are, and `1.0.0-beta` is not `1.0.0`.
pub fn is_skipped(skipped: &str, version: &str) -> bool {
    !skipped.is_empty()
        && !crate::updates::is_newer(version, skipped)
        && !crate::updates::is_newer(skipped, version)
}

/// The recently used font families as the settings file writes them: names
/// separated by commas, which no family name contains, since a comma is what
/// font configuration itself separates names with.
fn recent_fonts_from(value: &str) -> Vec<String> {
    let mut recent = Vec::new();
    for name in value.split(',').rev() {
        crate::fontlist::remember(&mut recent, name);
    }
    recent
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDERS: Folders = Folders { windows: "Alterion Open Test", unix: "alterion-open-test" };

    #[test]
    fn the_shared_keys_survive_a_round_trip_around_the_applications_own() {
        let settings = CoreSettings {
            user_name: "Ada Lovelace".into(),
            theme: ThemeChoice::ORDER[2],
            sign_in: true,
            idp_issuer: "https://auth.example.org".into(),
            skip_version: "1.0.2".into(),
            recent_fonts: vec!["Inter".into(), "Fira Sans".into()],
            ..CoreSettings::default()
        };
        let text = settings.to_text("\n[view]\nheadings = false\n", "\n[keyboard]\nsave = Ctrl+S\n");
        let values = Values::parse(&text);
        assert_eq!(CoreSettings::read(&values), settings);
        assert!(!values.flag("headings", true), "the application's own section is in the file");
        assert_eq!(values.text("save").as_deref(), Some("Ctrl+S"));
    }

    #[test]
    fn a_malformed_line_is_skipped_rather_than_failing_the_file() {
        let values = Values::parse("user_name = Ada\nthis is not a setting\n[section]\n# comment\n");
        assert_eq!(CoreSettings::read(&values).user_name, "Ada");
    }

    fn no_vars(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn windows_keeps_its_settings_in_appdata() {
        // The bug: every path in this application was worked out from
        // XDG_CONFIG_HOME or HOME/.config, both Unix variables that Windows
        // does not set, so all of them returned None there and nothing was
        // ever written. The settings, the recent list, the added dictionary
        // words, the recovery snapshots and the single instance port file all
        // forgot themselves on every launch.
        let appdata = |name: &str| match name {
            "APPDATA" => Some(PathBuf::from(r"C:\Users\ada\AppData\Roaming")),
            _ => None,
        };
        let home = Some(PathBuf::from(r"C:\Users\ada"));

        let root = resolve_config_root(true, FOLDERS, appdata, home.clone())
            .expect("Windows must resolve a config folder");
        // Compared by component, not as a string: `join` uses the separator
        // of whatever platform this is compiled on, so comparing the whole
        // path here would be testing the separator rather than the decision.
        assert!(root.ends_with("Alterion Open Test"), "got {root:?}");
        assert!(
            root.starts_with(PathBuf::from(r"C:\Users\ada\AppData\Roaming")),
            "got {root:?}"
        );

        // And with APPDATA missing, which happens under some service and
        // container accounts: the profile still gives an answer.
        let root = resolve_config_root(true, FOLDERS, no_vars, home)
            .expect("a profile is enough on its own");
        assert!(root.ends_with("Alterion Open Test"), "got {root:?}");
        assert!(root.to_string_lossy().contains("Roaming"), "got {root:?}");

        // With neither, nothing is invented.
        assert!(resolve_config_root(true, FOLDERS, no_vars, None).is_none());
    }

    #[test]
    fn unix_is_unchanged_so_nobodys_settings_move() {
        let xdg = |name: &str| match name {
            "XDG_CONFIG_HOME" => Some(PathBuf::from("/home/ada/.config")),
            _ => None,
        };
        let home = Some(PathBuf::from("/home/ada"));

        assert_eq!(
            resolve_config_root(false, FOLDERS, xdg, home.clone()),
            Some(PathBuf::from("/home/ada/.config/alterion-open-test"))
        );
        // Without XDG_CONFIG_HOME it falls to the home folder, as before.
        assert_eq!(
            resolve_config_root(false, FOLDERS, no_vars, home),
            Some(PathBuf::from("/home/ada/.config/alterion-open-test"))
        );
        // An empty variable is not an answer. Set-but-empty is common in
        // stripped environments and would otherwise resolve to a bare
        // "alterion-open-test" relative to wherever it was started.
        let empty = |name: &str| match name {
            "XDG_CONFIG_HOME" => Some(PathBuf::from("")),
            _ => None,
        };
        assert_eq!(
            resolve_config_root(false, FOLDERS, empty, Some(PathBuf::from("/home/ada"))),
            Some(PathBuf::from("/home/ada/.config/alterion-open-test"))
        );
        assert!(resolve_config_root(false, FOLDERS, no_vars, None).is_none());
    }

    #[test]
    fn the_two_platforms_never_agree_on_a_folder() {
        // Not a style point: if they ever resolved to the same place, one
        // platform's file layout would silently become the other's.
        let both = |name: &str| match name {
            "APPDATA" => Some(PathBuf::from(r"C:\Users\ada\AppData\Roaming")),
            "XDG_CONFIG_HOME" => Some(PathBuf::from("/home/ada/.config")),
            _ => None,
        };
        let home = Some(PathBuf::from("/home/ada"));
        assert_ne!(
            resolve_config_root(true, FOLDERS, both, home.clone()),
            resolve_config_root(false, FOLDERS, both, home)
        );
    }

    /// The shared settings as a file with nothing of the application's in it
    /// reads them.
    fn from_text(text: &str) -> CoreSettings {
        CoreSettings::read(&Values::parse(text))
    }

    #[test]
    fn recent_fonts_read_back_tidy() {
        let read = from_text("recent_fonts = Noto Sans, , noto sans, Cantarell, A, B, C, D");
        assert_eq!(read.recent_fonts, ["Noto Sans", "Cantarell", "A", "B", "C"]);
        assert!(from_text("recent_fonts =").recent_fonts.is_empty());
    }

    #[test]
    fn a_key_from_a_newer_build_is_ignored_rather_than_fatal() {
        let text = "[general]\nuser_name = Ada\nsomething_new = 42\n";
        let settings = from_text(text);
        assert_eq!(settings.user_name, "Ada");
        assert_eq!(settings.theme, ThemeChoice::default());
    }

    #[test]
    fn a_name_with_spaces_and_symbols_comes_back_whole() {
        let text = "user_name = Ada Lovelace-King\ncompany = Bits & Bobs, Ltd\n";
        let settings = from_text(text);
        assert_eq!(settings.user_name, "Ada Lovelace-King");
        assert_eq!(settings.company, "Bits & Bobs, Ltd");
    }

    #[test]
    fn the_theme_reads_back_whatever_case_it_was_written_in() {
        for text in ["theme = light", "theme = Light", "theme = LIGHT"] {
            assert_eq!(from_text(text).theme, ThemeChoice::Light);
        }
    }

    #[test]
    fn an_unrecognised_theme_falls_back_to_following_the_desktop() {
        assert_eq!(from_text("theme = puce").theme, ThemeChoice::System);
    }

    #[test]
    fn silencing_one_popup_leaves_the_other_alone() {
        // Two keys rather than one, because "stop telling me what changed" and
        // "stop asking me for money" are different requests.
        let quiet_notes = from_text("patch_notes = false");
        assert!(!quiet_notes.patch_notes);
        assert!(quiet_notes.support_page);

        let quiet_support = from_text("support_page = false");
        assert!(quiet_support.patch_notes);
        assert!(!quiet_support.support_page);
    }

    #[test]
    fn deleting_the_acknowledgement_asks_for_the_licence_again() {
        // The record is the only thing suppressing it, so a settings file
        // without one has to read as never acknowledged.
        assert!(from_text("").licence_acknowledged.is_empty());
        assert_eq!(
            from_text("acknowledged = 1.0.0-beta").licence_acknowledged,
            "1.0.0-beta"
        );
    }

    #[test]
    fn the_account_page_is_left_to_the_issuer_until_a_deployment_names_one() {
        // Empty is the answer, not a field waiting to be filled in: nearly
        // every provider keeps its account page under its own issuer, and
        // deriving it means nobody has to know that.
        assert!(CoreSettings::default().idp_account_url.is_empty());
        assert_eq!(
            from_text("idp_account_url = https://id.example.test/profile")
                .idp_account_url,
            "https://id.example.test/profile"
        );
    }

    #[test]
    fn update_checks_are_on_until_they_are_turned_off() {
        assert!(CoreSettings::default().update_check);
        assert!(!from_text("update_check = false").update_check);
    }

    #[test]
    fn nothing_is_skipped_until_somebody_skips_something() {
        assert!(CoreSettings::default().skip_version.is_empty());
        assert!(!is_skipped("", "1.0.2"));
    }

    #[test]
    fn the_skipped_version_travels_through_the_file_with_everything_else() {
        // Its own assertion as well as the round trip above, because this is
        // the key whose loss would silently start offering a version somebody
        // has already refused.
        let settings = CoreSettings {
            skip_version: "1.0.2".into(),
            ..CoreSettings::default()
        };
        assert_eq!(from_text(&settings.to_text("", "")).skip_version, "1.0.2");
        assert_eq!(
            from_text("skip_version = 1.0.2-beta.2").skip_version,
            "1.0.2-beta.2"
        );
    }

    #[test]
    fn deleting_the_line_by_hand_offers_the_version_again() {
        // The record is the only thing suppressing the offer, so a file
        // without one has to read as nothing skipped.
        assert!(from_text("update_check = true").skip_version.is_empty());
        assert!(!is_skipped(&from_text("").skip_version, "1.0.2"));
    }

    #[test]
    fn only_the_skipped_version_itself_is_suppressed() {
        assert!(is_skipped("1.0.2", "1.0.2"));
        // The whole feature: newer releases keep coming.
        assert!(!is_skipped("1.0.2", "1.0.3"));
        assert!(!is_skipped("1.0.9", "1.0.10"));
        // And an older one is not resurrected by the skip either. It would
        // never be offered anyway, since only something newer than the running
        // copy is ever found, but the rule must not read as a ceiling.
        assert!(!is_skipped("1.0.2", "1.0.1"));
    }

    #[test]
    fn a_skip_is_matched_as_a_version_rather_than_as_text() {
        // Written 1.0.02 by hand, or padded by a release script, is the same
        // release and must stay skipped.
        assert!(is_skipped("1.0.2", "1.0.2+build.7"));
        // A pre-release is a different release from the version it leads to,
        // which comparing text would get wrong in both directions.
        assert!(!is_skipped("1.0.2-beta", "1.0.2"));
        assert!(!is_skipped("1.0.2", "1.0.2-beta"));
    }

    #[test]
    fn a_skip_the_running_copy_has_passed_is_forgotten() {
        // Somebody who ran the installer by hand is now on the version they
        // skipped, or past it, and the record describes a release nobody can
        // be offered any more.
        let mut caught_up = CoreSettings {
            skip_version: "1.0.2".into(),
            ..CoreSettings::default()
        };
        caught_up.forget_a_spent_skip("1.0.2");
        assert!(caught_up.skip_version.is_empty());

        let mut overtaken = CoreSettings {
            skip_version: "1.0.2".into(),
            ..CoreSettings::default()
        };
        overtaken.forget_a_spent_skip("1.0.3");
        assert!(overtaken.skip_version.is_empty());

        // Still ahead, so still worth honouring.
        let mut still_ahead = CoreSettings {
            skip_version: "1.0.2".into(),
            ..CoreSettings::default()
        };
        still_ahead.forget_a_spent_skip("1.0.1");
        assert_eq!(still_ahead.skip_version, "1.0.2");
    }

    #[test]
    fn a_skip_that_is_not_a_version_is_dropped_rather_than_silencing_everything() {
        // Comparison treats anything unparseable as equal to everything, so a
        // hand typed `skip_version = yes` would suppress every release. It is
        // not newer than the running version, so it goes on the next start.
        let mut nonsense = CoreSettings {
            skip_version: "yes".into(),
            ..CoreSettings::default()
        };
        nonsense.forget_a_spent_skip("1.0.1");
        assert!(nonsense.skip_version.is_empty());
    }
}
