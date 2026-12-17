//! Which applications the bridge can talk to, and where each keeps its ticket.
//!
//! The bridge is one program for every Alterion application, so it has to be
//! told which one to reach (`alterion-mcp project`) and has to find that
//! application's config folder without the application's help, since the
//! application may not be running yet. The folder rules here are the same ones
//! each application uses for its own settings; a test in the application holds
//! the two together.

use std::path::PathBuf;

use crate::catalogue::ToolSpec;

/// One application the bridge can drive.
#[derive(Debug)]
pub struct AppIdentity {
    /// What the bridge is told on its command line, and what both ends say in
    /// their greeting so neither talks to the wrong application.
    pub key: &'static str,
    /// The product name, for messages a person reads.
    pub name: &'static str,
    /// The config folder's name under `XDG_CONFIG_HOME` or `~/.config`.
    pub unix_folder: &'static str,
    /// The config folder's name under `%APPDATA%`.
    pub windows_folder: &'static str,
    /// The program that starts the application, found beside the bridge or on
    /// the `PATH`.
    pub launcher: &'static str,
    /// What the assistant is told about the application as a whole.
    pub guide: &'static str,
    /// The tools the application executes.
    pub tools: fn() -> Vec<ToolSpec>,
}

/// Alterion Open Project.
pub const PROJECT: AppIdentity = AppIdentity {
    key: "project",
    name: "Alterion Open Project",
    unix_folder: "alterion-open-project",
    windows_folder: "Alterion Open Project",
    launcher: "alterion-launcher",
    guide: crate::catalogue::project::GUIDE,
    tools: crate::catalogue::project::tools,
};

/// Alterion Open Docs.
pub const DOCS: AppIdentity = AppIdentity {
    key: "docs",
    name: "Alterion Open Docs",
    unix_folder: "alterion-open-docs",
    windows_folder: "Alterion Open Docs",
    launcher: "alterion-docs-launcher",
    guide: crate::catalogue::docs::GUIDE,
    tools: crate::catalogue::docs::tools,
};

/// Every application the bridge knows. The other siblings join here.
pub const ALL: [&AppIdentity; 2] = [&PROJECT, &DOCS];

/// The application a command line names, if it names one.
pub fn by_key(key: &str) -> Option<&'static AppIdentity> {
    ALL.into_iter().find(|app| app.key.eq_ignore_ascii_case(key))
}

/// The name of the ticket file inside an application's config folder.
pub const TICKET_FILE: &str = "mcp.json";

impl AppIdentity {
    /// The application's config folder on this machine.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir_with(cfg!(windows), |name| std::env::var_os(name).map(PathBuf::from), home_dir())
    }

    /// The decision behind [`AppIdentity::config_dir`], with the platform and
    /// the environment handed in so both platforms' answers can be tested on
    /// either. The rules are the application's own: `APPDATA` on Windows, then
    /// the profile's `AppData\Roaming`; elsewhere `XDG_CONFIG_HOME`, then
    /// `~/.config`.
    pub fn config_dir_with(
        &self,
        windows: bool,
        var: impl Fn(&str) -> Option<PathBuf>,
        home: Option<PathBuf>,
    ) -> Option<PathBuf> {
        let present = |name: &str| var(name).filter(|path| !path.as_os_str().is_empty());
        if windows {
            if let Some(appdata) = present("APPDATA") {
                return Some(appdata.join(self.windows_folder));
            }
            return home.map(|home| home.join("AppData").join("Roaming").join(self.windows_folder));
        }
        let base = present("XDG_CONFIG_HOME").or_else(|| home.map(|home| home.join(".config")))?;
        Some(base.join(self.unix_folder))
    }

    /// Where the running application writes its ticket.
    pub fn ticket_path(&self) -> Option<PathBuf> {
        self.config_dir().map(|dir| dir.join(TICKET_FILE))
    }
}

/// The user's home folder, by the same variables the applications read.
fn home_dir() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["USERPROFILE", "HOME"] } else { &["HOME", "USERPROFILE"] };
    for name in names {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(value));
        }
    }
    match (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
        (Some(drive), Some(path)) => {
            let mut joined = PathBuf::from(drive);
            joined.push(path);
            Some(joined)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_names_an_application_by_its_key() {
        assert_eq!(by_key("project").map(|app| app.name), Some("Alterion Open Project"));
        assert_eq!(by_key("Project").map(|app| app.key), Some("project"));
        assert_eq!(by_key("docs").map(|app| app.name), Some("Alterion Open Docs"));
        assert!(by_key("spreadsheet").is_none());
    }

    #[test]
    fn the_ticket_lives_in_the_config_folder_on_both_platforms() {
        let env = |name: &str| match name {
            "APPDATA" => Some(PathBuf::from("C:/Users/ada/AppData/Roaming")),
            "XDG_CONFIG_HOME" => Some(PathBuf::from("/home/ada/.xdg")),
            _ => None,
        };
        assert_eq!(
            PROJECT.config_dir_with(true, env, None),
            Some(PathBuf::from("C:/Users/ada/AppData/Roaming/Alterion Open Project"))
        );
        assert_eq!(
            PROJECT.config_dir_with(false, env, None),
            Some(PathBuf::from("/home/ada/.xdg/alterion-open-project"))
        );
        assert_eq!(
            PROJECT.config_dir_with(false, |_| None, Some(PathBuf::from("/home/ada"))),
            Some(PathBuf::from("/home/ada/.config/alterion-open-project"))
        );
    }
}
