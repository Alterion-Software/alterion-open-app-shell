//! Installing checked fonts for the current user, with no administrator.
//!
//! | Platform | Folder | Then |
//! |---|---|---|
//! | Linux and the BSDs | `~/.local/share/fonts/alterion/<family>/` (`$XDG_DATA_HOME` when set) | `fc-cache -f` on that folder, if fontconfig is there |
//! | Windows | `%LOCALAPPDATA%\Microsoft\Windows\Fonts` | an `HKCU` Fonts registry value per file, and the font added to the session |
//! | macOS | `~/Library/Fonts` | nothing: the system watches the folder |
//!
//! Only files that came through [`FontFile::read`] are written, under their
//! checked names, into the one folder, so a write cannot land anywhere else.
//! Each is written beside its final name first and renamed into place, so a
//! half written font is never left where a text system would load it.

use std::path::{Path, PathBuf};

use crate::face::{FontFile, folder_name, safe_file_name};

/// Which platform's conventions to install by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// Linux and the other Unix desktops that use fontconfig.
    Unix,
    Windows,
    MacOs,
}

impl Platform {
    /// The platform this program was built for.
    pub fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Unix
        }
    }
}

/// The current user's folders the install folder is worked out from.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// `HOME`, or `USERPROFILE` on Windows.
    pub home: Option<PathBuf>,
    /// `XDG_DATA_HOME`, when it is set to an absolute path.
    pub data_home: Option<PathBuf>,
    /// `LOCALAPPDATA`, on Windows.
    pub local_app_data: Option<PathBuf>,
}

impl Places {
    /// This user's, from the environment.
    pub fn of_this_user() -> Places {
        let absolute = |name: &str| {
            std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
        };
        Places {
            home: absolute("HOME").or_else(|| absolute("USERPROFILE")),
            data_home: absolute("XDG_DATA_HOME"),
            local_app_data: absolute("LOCALAPPDATA"),
        }
    }
}

/// The folder a family's files go in, or `None` when the user's folders are
/// not known.
pub fn folder(platform: Platform, places: &Places, family: &str) -> Option<PathBuf> {
    match platform {
        Platform::Unix => {
            let data = places
                .data_home
                .clone()
                .or_else(|| places.home.as_ref().map(|home| home.join(".local").join("share")))?;
            Some(data.join("fonts").join("alterion").join(folder_name(family)))
        }
        Platform::Windows => {
            Some(places.local_app_data.as_ref()?.join("Microsoft").join("Windows").join("Fonts"))
        }
        Platform::MacOs => Some(places.home.as_ref()?.join("Library").join("Fonts")),
    }
}

/// What an install did.
#[derive(Clone, Debug)]
pub struct Installed {
    /// The family as the document's substitute or font is called.
    pub family: String,
    pub folder: PathBuf,
    /// Every file written, or already there with the same bytes.
    pub paths: Vec<PathBuf>,
    /// The files themselves, so the running application can load the bytes
    /// without reading them back.
    pub files: Vec<FontFile>,
}

/// Install a family's checked files for this user on this machine.
pub fn install(family: &str, files: Vec<FontFile>) -> Result<Installed, String> {
    let platform = Platform::current();
    let folder = folder(platform, &Places::of_this_user(), family)
        .ok_or("This account has no home folder to install fonts into.")?;
    let paths = write_into(&folder, &files)?;
    after_install(&folder, &paths, &files);
    Ok(Installed { family: family.to_string(), folder, paths, files })
}

/// Write the files into a folder, made if it is not there.
pub fn write_into(folder: &Path, files: &[FontFile]) -> Result<Vec<PathBuf>, String> {
    alterion_fs::create_dir_all(folder)
        .map_err(|why| format!("Could not make the font folder {}: {why}", folder.display()))?;
    let mut paths = Vec::new();
    for file in files {
        // Checked when the file was read; checked again because this is
        // where a bad name would do harm.
        let name = safe_file_name(&file.file_name)?;
        let target = folder.join(name);
        if target.parent() != Some(folder) {
            return Err(format!("{name} would not land in the font folder."));
        }
        if alterion_fs::read(&target).is_ok_and(|there| there == file.bytes) {
            paths.push(target);
            continue;
        }
        let partial = folder.join(format!("{name}.part"));
        alterion_fs::write(&partial, &file.bytes)
            .map_err(|why| format!("Could not write {name}: {why}"))?;
        if let Err(why) = alterion_fs::rename(&partial, &target) {
            let _ = alterion_fs::remove_file(&partial);
            return Err(format!("Could not put {name} in place: {why}"));
        }
        paths.push(target);
    }
    Ok(paths)
}

/// Tell fontconfig about the new folder. Not every machine has fontconfig,
/// and a cache it fails to update is rebuilt at the next login, so a failure
/// changes nothing worth reporting: the running application loads the fonts
/// itself.
#[cfg(not(any(windows, target_os = "macos")))]
fn after_install(folder: &Path, _paths: &[PathBuf], _files: &[FontFile]) {
    let _ = std::process::Command::new("fc-cache")
        .arg("-f")
        .arg(folder)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// macOS watches `~/Library/Fonts` itself.
#[cfg(target_os = "macos")]
fn after_install(_folder: &Path, _paths: &[PathBuf], _files: &[FontFile]) {}

/// Register each file under `HKCU`, which is what makes a per-user font
/// installed on Windows 10 1809 and later, and add it to the session so other
/// programs see it before the next login.
#[cfg(windows)]
fn after_install(_folder: &Path, paths: &[PathBuf], files: &[FontFile]) {
    for (path, file) in paths.iter().zip(files) {
        let stem = Path::new(&file.file_name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| file.file_name.clone());
        let kind = if file.file_name.to_ascii_lowercase().ends_with(".otf") { "OpenType" } else { "TrueType" };
        windows::register(&format!("{stem} ({kind})"), path);
    }
}

#[cfg(windows)]
mod windows {
    //! The two calls, declared rather than pulled in.

    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const REG_SZ: u32 = 1;
    /// `HKEY_CURRENT_USER`, a predefined handle.
    const HKEY_CURRENT_USER: isize = -2147483647;
    const FONTS_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegSetKeyValueW(
            key: *mut c_void,
            sub_key: *const u16,
            value_name: *const u16,
            kind: u32,
            data: *const c_void,
            size: u32,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn AddFontResourceW(file: *const u16) -> i32;
    }

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// One font file's registry value and session registration. Failures are
    /// left alone: the application loads the font itself either way.
    pub fn register(value_name: &str, path: &Path) {
        let key = wide(FONTS_KEY.as_ref());
        let name = wide(value_name.as_ref());
        let data = wide(path.as_os_str());
        let Ok(size) = u32::try_from(data.len() * 2) else {
            return;
        };
        // Safe: every pointer is to a live, null terminated buffer that
        // outlives the call, and the size is that of `data` in bytes.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER as *mut c_void,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                size,
            );
            AddFontResourceW(data.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTER: &[u8] = include_bytes!("../../alterion-open-app-shell/assets/fonts/InterVariable.ttf");

    /// A fresh folder under the system's temporary folder, removed when done.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("alterion-fonts-{name}-{}", std::process::id()));
            let _ = alterion_fs::remove_dir_all(&path);
            alterion_fs::create_dir_all(&path).expect("scratch folder");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = alterion_fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn each_platform_installs_into_the_users_own_folder() {
        let scratch = Scratch::new("places");
        let home = scratch.0.join("home");
        let places = Places {
            home: Some(home.clone()),
            data_home: None,
            local_app_data: Some(scratch.0.join("AppData").join("Local")),
        };
        assert_eq!(
            folder(Platform::Unix, &places, "Carlito"),
            Some(home.join(".local/share/fonts/alterion/Carlito"))
        );
        assert_eq!(
            folder(Platform::Windows, &places, "Carlito"),
            Some(scratch.0.join("AppData/Local/Microsoft/Windows/Fonts"))
        );
        assert_eq!(folder(Platform::MacOs, &places, "Carlito"), Some(home.join("Library/Fonts")));

        let xdg = Places { data_home: Some(scratch.0.join("data")), ..places.clone() };
        assert_eq!(
            folder(Platform::Unix, &xdg, "Noto Sans"),
            Some(scratch.0.join("data/fonts/alterion/Noto Sans"))
        );

        // A family name cannot steer the folder.
        let sneaky = folder(Platform::Unix, &places, "../../../etc").expect("a folder");
        assert!(sneaky.starts_with(home.join(".local/share/fonts/alterion")), "{}", sneaky.display());

        assert_eq!(folder(Platform::Windows, &Places::default(), "Carlito"), None);
        assert_eq!(folder(Platform::MacOs, &Places::default(), "Carlito"), None);
        assert_eq!(folder(Platform::Unix, &Places::default(), "Carlito"), None);
    }

    #[test]
    fn files_are_written_into_the_folder_and_nowhere_else() {
        let scratch = Scratch::new("write");
        let places = Places { home: Some(scratch.0.clone()), ..Places::default() };
        for platform in [Platform::Unix, Platform::Windows, Platform::MacOs] {
            let places = Places { local_app_data: Some(scratch.0.join("local")), ..places.clone() };
            let target = folder(platform, &places, "Inter Variable").expect("folder");
            let file = FontFile::read("InterVariable.ttf", INTER.to_vec()).expect("a font");
            let written = write_into(&target, std::slice::from_ref(&file)).expect("written");
            assert_eq!(written, [target.join("InterVariable.ttf")]);
            assert_eq!(alterion_fs::read(&written[0]).expect("read back"), INTER);
            // Nothing left half written beside it.
            let names: Vec<_> = alterion_fs::read_dir(&target)
                .expect("list")
                .map(|entry| entry.expect("entry").file_name())
                .collect();
            assert_eq!(names, ["InterVariable.ttf"]);
            // Again, unchanged: fine.
            assert_eq!(write_into(&target, &[file]).expect("again"), written);
        }
    }

    #[test]
    fn a_file_with_a_bad_name_is_not_written() {
        let scratch = Scratch::new("bad");
        let file = FontFile { file_name: "../escape.ttf".into(), bytes: INTER.to_vec(), families: Vec::new() };
        assert!(write_into(&scratch.0.join("fonts"), &[file]).is_err());
        assert!(!scratch.0.join("escape.ttf").exists());
    }
}
