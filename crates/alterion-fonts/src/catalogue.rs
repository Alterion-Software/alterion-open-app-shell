//! What may be offered for a font a document names.
//!
//! Three answers, and only three:
//!
//! - The font itself, when it is a Google Fonts family. Every family in that
//!   library is under the SIL Open Font License, the Apache License or the
//!   Ubuntu Font Licence, all of which allow it to be copied and passed on.
//! - A free font in its place, when the font is a Microsoft one that may not
//!   be passed on. Metric-compatible where such a font exists (Carlito has
//!   Calibri's advance widths, so the lines break where they broke in Word),
//!   and a clearly labelled look-alike where none does. The substitute is
//!   installed under its own name; the document keeps the name it had, and
//!   the application draws that name in the substitute.
//! - Nothing, and why.
//!
//! Microsoft's fonts are never downloaded, from Microsoft or anywhere else:
//! their licence ties them to Windows and Office.
//!
//! # Refreshing the Google Fonts index
//!
//! `google-fonts.tsv` is generated from the google/fonts repository at one
//! commit, [`COMMIT`], and every download is fetched from that same commit, so
//! a file the index lists is a file that exists. To move to a newer commit:
//!
//! ```sh
//! sha=$(curl -s -H 'Accept: application/vnd.github.sha' \
//!   https://api.github.com/repos/google/fonts/commits/main)
//! curl -s "https://api.github.com/repos/google/fonts/git/trees/$sha?recursive=1" > tree.json
//! jq -r '.tree[] | select(.type=="blob")
//!   | select(.path|test("^(ofl|apache|ufl)/[^/]+/[^/]+\\.(ttf|otf)$"))
//!   | "\(.path)\t\(.size)"' tree.json > fonts.tsv
//! jq -r '.tree[] | select(.path|test("^(ofl|apache|ufl)/[^/]+/METADATA.pb$"))
//!   | .path | split("/")[1]' tree.json | sort -u > withmeta.txt
//! awk -F'\t' '{split($1,a,"/"); k=a[2]"\t"a[1]; s[k]+=$2}
//!   END {for (k in s) printf "%s\t%d\n", k, int((s[k]+1023)/1024)}' fonts.tsv \
//!   | LC_ALL=C sort > index.tsv
//! awk -F'\t' 'NR==FNR {m[$1]=1; next} ($1 in m) && $1 ~ /^[a-z0-9]+$/' \
//!   withmeta.txt index.tsv
//! ```
//!
//! then put the last command's output under the comment lines at the top of
//! `google-fonts.tsv`, and write the new commit into those lines and into
//! [`COMMIT`]. A test checks the two agree.

/// The google/fonts commit the index was made from and downloads come from.
pub const COMMIT: &str = "99c71a05dd6b9e1224bd42d3ecef52ad91f72f65";

/// The most one family may weigh, every file together.
pub const FAMILY_LIMIT_BYTES: u64 = 20 * 1024 * 1024;

/// Family folder, licence folder and size in KiB, one family per line.
const INDEX: &str = include_str!("google-fonts.tsv");

/// The licence a family is under. Each allows the font to be redistributed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Licence {
    Ofl,
    Apache,
    Ufl,
}

impl Licence {
    /// The licence's name, as the consent question shows it.
    pub fn name(self) -> &'static str {
        match self {
            Licence::Ofl => "SIL Open Font License 1.1",
            Licence::Apache => "Apache License 2.0",
            Licence::Ufl => "Ubuntu Font Licence 1.0",
        }
    }

    /// The folder of the google/fonts repository the family sits in.
    pub fn folder(self) -> &'static str {
        match self {
            Licence::Ofl => "ofl",
            Licence::Apache => "apache",
            Licence::Ufl => "ufl",
        }
    }

    fn from_folder(folder: &str) -> Option<Licence> {
        match folder {
            "ofl" => Some(Licence::Ofl),
            "apache" => Some(Licence::Apache),
            "ufl" => Some(Licence::Ufl),
            _ => None,
        }
    }
}

/// One Google Fonts family, as the index knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    /// The family's name as offered: the name the document asked for, or the
    /// substitute's.
    pub name: String,
    /// The family's folder in the repository.
    pub folder: &'static str,
    pub licence: Licence,
    /// The font files together, in KiB, as the index recorded them.
    pub kib: u32,
}

impl Family {
    /// The family's folder at the pinned commit, as a path under the host.
    fn path(&self) -> String {
        format!("/google/fonts/{COMMIT}/{}/{}", self.licence.folder(), self.folder)
    }

    /// Where the list of the family's files is fetched from.
    pub fn metadata_url(&self) -> String {
        format!("https://raw.githubusercontent.com{}/METADATA.pb", self.path())
    }

    /// Where one of the family's files is fetched from. Brackets, which
    /// variable font files have in their names, are percent encoded.
    pub fn file_url(&self, file: &str) -> String {
        let encoded = file.replace('[', "%5B").replace(']', "%5D");
        format!("https://raw.githubusercontent.com{}/{encoded}", self.path())
    }

    /// The page a person can open to see the family and its licence file.
    pub fn source_url(&self) -> String {
        format!(
            "https://github.com/google/fonts/tree/{COMMIT}/{}/{}",
            self.licence.folder(),
            self.folder
        )
    }

    /// Roughly how much the download is, in words.
    pub fn size_text(&self) -> String {
        if self.kib < 1024 {
            format!("{} KB", self.kib.max(1))
        } else {
            format!("{:.1} MB", f64::from(self.kib) / 1024.0)
        }
    }

    /// Whether the family is over [`FAMILY_LIMIT_BYTES`].
    pub fn too_large(&self) -> bool {
        u64::from(self.kib) * 1024 > FAMILY_LIMIT_BYTES
    }
}

/// How a substitute stands in for the font it replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Same advance widths, so lines and pages break where they did.
    MetricCompatible,
    /// A similar design with different widths: the text looks close, and the
    /// lines may break in other places.
    LookAlike,
}

/// What can be done about one missing font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// The font itself.
    Font { asked: String, family: Family },
    /// A free font in its place.
    Substitute { asked: String, kind: Kind, family: Family },
    /// Nothing that may be downloaded.
    Unavailable { asked: String, reason: String },
}

impl Offer {
    /// The name the document asked for.
    pub fn asked(&self) -> &str {
        match self {
            Offer::Font { asked, .. } | Offer::Substitute { asked, .. } | Offer::Unavailable { asked, .. } => {
                asked
            }
        }
    }

    /// The family that would be downloaded, if any.
    pub fn family(&self) -> Option<&Family> {
        match self {
            Offer::Font { family, .. } | Offer::Substitute { family, .. } => Some(family),
            Offer::Unavailable { .. } => None,
        }
    }

    /// One line saying what this is: "Carlito (metric-compatible with
    /// Calibri)", "Lato", or why nothing is offered.
    pub fn describe(&self) -> String {
        match self {
            Offer::Font { family, .. } => family.name.clone(),
            Offer::Substitute { asked, kind: Kind::MetricCompatible, family } => {
                format!("{} (metric-compatible with {asked})", family.name)
            }
            Offer::Substitute { asked, kind: Kind::LookAlike, family } => format!(
                "{} (looks like {asked}, not metric-compatible, so lines may break in other places)",
                family.name
            ),
            Offer::Unavailable { reason, .. } => format!("Not available for download: {reason}"),
        }
    }
}

/// A family name reduced to what the index keys on: lower case letters and
/// digits only. "Open Sans" and "OpenSans" are the same family.
pub fn key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Microsoft fonts with a free font to put in their place: the names they
/// answer to (as [`key`]s), the substitute, and how close it is.
///
/// Selawik is Segoe UI's metric-compatible twin, but it is published only
/// inside release archives, not as font files the allowed hosts serve, so
/// Segoe UI is offered Noto Sans as a look-alike instead. Liberation Sans,
/// Serif and Mono are the same story; Arimo, Tinos and Cousine are the same
/// designs and the same metrics, and are in Google Fonts.
const SUBSTITUTES: &[(&[&str], &str, Kind)] = &[
    (&["calibri"], "Carlito", Kind::MetricCompatible),
    (&["cambria"], "Caladea", Kind::MetricCompatible),
    (&["arial", "arialmt", "helvetica"], "Arimo", Kind::MetricCompatible),
    (&["timesnewroman", "timesnewromanpsmt", "times"], "Tinos", Kind::MetricCompatible),
    (&["couriernew", "couriernewpsmt", "courier"], "Cousine", Kind::MetricCompatible),
    (&["georgia"], "Gelasio", Kind::MetricCompatible),
    (&["segoeui"], "Noto Sans", Kind::LookAlike),
    (&["helveticaneue"], "Arimo", Kind::LookAlike),
    (&["calibrilight"], "Carlito", Kind::LookAlike),
    (&["aptos"], "Inter", Kind::LookAlike),
    (&["verdana"], "Open Sans", Kind::LookAlike),
    (&["tahoma"], "Noto Sans", Kind::LookAlike),
    (&["consolas"], "Inconsolata", Kind::LookAlike),
    (&["garamond"], "EB Garamond", Kind::LookAlike),
];

/// Fonts that come with Windows or Office and have no free substitute here.
/// Their licences forbid passing them on, so they are named as such rather
/// than looked for.
const MICROSOFT: &[&str] = &[
    "arialblack",
    "arialnarrow",
    "arialunicodems",
    "bahnschrift",
    "bookantiqua",
    "bookmanoldstyle",
    "cambriamath",
    "candara",
    "centurygothic",
    "comicsansms",
    "constantia",
    "corbel",
    "ebrima",
    "franklingothicbook",
    "franklingothicmedium",
    "gabriola",
    "gadugi",
    "gillsansmt",
    "impact",
    "javanesetext",
    "leelawadeeui",
    "lucidaconsole",
    "lucidasans",
    "lucidasansunicode",
    "malgungothic",
    "mangal",
    "marlett",
    "meiryo",
    "monotypecorsiva",
    "msgothic",
    "msmincho",
    "mssansserif",
    "msserif",
    "mvboli",
    "myanmartext",
    "nirmalaui",
    "palatinolinotype",
    "simhei",
    "simsun",
    "sylfaen",
    "symbol",
    "trebuchetms",
    "webdings",
    "wingdings",
    "wingdings2",
    "wingdings3",
    "yugothic",
];

/// Name prefixes that are Microsoft's whatever follows: the Segoe and Aptos
/// families' other cuts, and everything called "Microsoft ...".
const MICROSOFT_PREFIXES: &[&str] = &["segoe", "aptos", "microsoft", "sitka"];

/// The free font put in place of a Microsoft one, and how close it is.
pub fn substitute_for(asked: &str) -> Option<(&'static str, Kind)> {
    let asked = key(asked);
    SUBSTITUTES
        .iter()
        .find(|(names, _, _)| names.contains(&asked.as_str()))
        .map(|(_, substitute, kind)| (*substitute, *kind))
}

/// Whether a name is a font whose licence forbids passing it on: Microsoft's,
/// and the Helvetica, Times and Courier the substitute table also covers.
pub fn is_restricted(asked: &str) -> bool {
    let asked = key(asked);
    MICROSOFT.contains(&asked.as_str())
        || MICROSOFT_PREFIXES.iter().any(|prefix| asked.starts_with(prefix))
        || SUBSTITUTES.iter().any(|(names, _, _)| names.contains(&asked.as_str()))
}

/// The Google Fonts family with this name, if the index has it.
pub fn google(name: &str) -> Option<Family> {
    let wanted = key(name);
    if wanted.is_empty() {
        return None;
    }
    INDEX
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some((fields.next()?, fields.next()?, fields.next()?))
        })
        .find(|(folder, _, _)| *folder == wanted)
        .and_then(|(folder, licence, kib)| {
            Some(Family {
                name: name.trim().to_string(),
                folder,
                licence: Licence::from_folder(licence)?,
                kib: kib.parse().ok()?,
            })
        })
}

/// What can be offered for a font a document names.
pub fn offer(asked: &str) -> Offer {
    let asked = asked.trim().to_string();
    if key(&asked).is_empty() {
        return Offer::Unavailable { asked, reason: "the document names no font here.".into() };
    }
    if let Some((substitute, kind)) = substitute_for(&asked) {
        return match google(substitute) {
            Some(family) if family.too_large() => too_large(asked, &family),
            Some(family) => Offer::Substitute { asked, kind, family },
            None => Offer::Unavailable {
                reason: format!(
                    "{asked} is a Microsoft font, which may not be passed on, and its substitute {substitute} \
                     is not in this copy's font index."
                ),
                asked,
            },
        };
    }
    if is_restricted(&asked) {
        return Offer::Unavailable {
            reason: format!(
                "{asked} is a Microsoft font. Its licence lets it be used with Windows and Office \
                 but not copied from anywhere else, and there is no free font made to stand in for it."
            ),
            asked,
        };
    }
    match google(&asked) {
        Some(family) if family.too_large() => too_large(asked, &family),
        Some(family) => Offer::Font { asked, family },
        None => Offer::Unavailable {
            reason: format!(
                "{asked} is not in the Google Fonts library, the only source this application \
                 downloads from, so there is no copy it knows may be shared. Its maker may sell \
                 or give it away on their own site."
            ),
            asked,
        },
    }
}

fn too_large(asked: String, family: &Family) -> Offer {
    Offer::Unavailable {
        reason: format!(
            "{} is {}, more than the {} MB a download may be.",
            family.name,
            family.size_text(),
            FAMILY_LIMIT_BYTES / (1024 * 1024)
        ),
        asked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_header_names_the_commit_downloads_come_from() {
        assert!(INDEX.lines().take(5).any(|line| line.starts_with('#') && line.contains(COMMIT)));
    }

    #[test]
    fn every_index_line_parses() {
        let mut count = 0;
        for line in INDEX.lines().filter(|line| !line.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 3, "{line}");
            assert!(fields[0].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{line}");
            assert!(Licence::from_folder(fields[1]).is_some(), "{line}");
            assert!(fields[2].parse::<u32>().is_ok(), "{line}");
            count += 1;
        }
        assert!(count > 1500, "only {count} families");
    }

    #[test]
    fn a_family_is_found_however_its_name_is_spaced_or_cased() {
        for name in ["Open Sans", "OpenSans", "open sans", "OPEN-SANS"] {
            let family = google(name).unwrap_or_else(|| panic!("{name} not found"));
            assert_eq!(family.folder, "opensans");
            assert_eq!(family.licence, Licence::Ofl);
        }
        assert_eq!(google("EB Garamond").map(|f| f.folder), Some("ebgaramond"));
        assert_eq!(google("Roboto").map(|f| f.licence), Some(Licence::Ofl));
        assert_eq!(google("No Such Family Anywhere"), None);
        assert_eq!(google(""), None);
        assert_eq!(google("   "), None);
    }

    #[test]
    fn urls_point_at_the_pinned_commit_on_the_one_host() {
        let family = google("Carlito").expect("Carlito");
        assert_eq!(
            family.metadata_url(),
            format!("https://raw.githubusercontent.com/google/fonts/{COMMIT}/ofl/carlito/METADATA.pb")
        );
        assert_eq!(
            family.file_url("Carlito-Regular.ttf"),
            format!("https://raw.githubusercontent.com/google/fonts/{COMMIT}/ofl/carlito/Carlito-Regular.ttf")
        );
        assert!(
            google("Inter").expect("Inter").file_url("Inter[opsz,wght].ttf").ends_with("/Inter%5Bopsz,wght%5D.ttf")
        );
        assert!(family.source_url().starts_with("https://github.com/google/fonts/tree/"));
    }

    #[test]
    fn metric_compatible_substitutes_are_offered_for_microsoft_fonts() {
        for (asked, substitute) in [
            ("Calibri", "Carlito"),
            ("Cambria", "Caladea"),
            ("Arial", "Arimo"),
            ("Helvetica", "Arimo"),
            ("Times New Roman", "Tinos"),
            ("Courier New", "Cousine"),
            ("Georgia", "Gelasio"),
        ] {
            match offer(asked) {
                Offer::Substitute { kind: Kind::MetricCompatible, family, .. } => {
                    assert_eq!(family.name, substitute, "{asked}");
                    assert_eq!(key(&family.name), family.folder, "{asked}");
                }
                other => panic!("{asked}: {other:?}"),
            }
        }
        assert_eq!(
            offer("Calibri").describe(),
            "Carlito (metric-compatible with Calibri)"
        );
    }

    #[test]
    fn fonts_with_no_metric_twin_get_a_labelled_look_alike() {
        for (asked, substitute) in [
            ("Segoe UI", "Noto Sans"),
            ("Aptos", "Inter"),
            ("Verdana", "Open Sans"),
            ("Tahoma", "Noto Sans"),
            ("Consolas", "Inconsolata"),
        ] {
            let offered = offer(asked);
            match &offered {
                Offer::Substitute { kind: Kind::LookAlike, family, .. } => assert_eq!(family.name, substitute),
                other => panic!("{asked}: {other:?}"),
            }
            assert!(offered.describe().contains("not metric-compatible"), "{}", offered.describe());
        }
    }

    #[test]
    fn microsoft_fonts_are_never_offered_themselves() {
        for asked in ["Wingdings", "Segoe Print", "Aptos Display", "Trebuchet MS", "Comic Sans MS", "Candara"] {
            match offer(asked) {
                Offer::Unavailable { reason, .. } => assert!(reason.contains("Microsoft"), "{asked}: {reason}"),
                other => panic!("{asked}: {other:?}"),
            }
        }
        // The substitute is offered, never the font.
        for asked in ["Calibri", "Arial", "Segoe UI", "Consolas"] {
            let offered = offer(asked);
            let family = offered.family().expect("a substitute");
            assert_ne!(key(&family.name), key(asked));
            assert!(is_restricted(asked));
        }
    }

    #[test]
    fn a_google_family_is_offered_under_its_own_name() {
        match offer("Lato") {
            Offer::Font { asked, family } => {
                assert_eq!(asked, "Lato");
                assert_eq!(family.name, "Lato");
                assert!(!family.too_large());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn anything_else_is_not_available_and_says_why() {
        match offer("Some Commercial Face") {
            Offer::Unavailable { reason, .. } => assert!(reason.contains("Google Fonts")),
            other => panic!("{other:?}"),
        }
        assert!(matches!(offer(""), Offer::Unavailable { .. }));
        assert!(offer("Some Commercial Face").describe().starts_with("Not available for download"));
    }

    #[test]
    fn a_family_over_the_limit_is_not_offered() {
        // The largest families in the library are CJK, well over 20 MB.
        match offer("LXGW WenKai TC") {
            Offer::Unavailable { reason, .. } => assert!(reason.contains("20 MB"), "{reason}"),
            other => panic!("{other:?}"),
        }
    }
}
