use std::path::Path;
use usvg::fontdb::{Database, Source};
use usvg::roxmltree::{Document, Node};

#[cfg(target_os = "android")]
const FONT_DIRS: &[&str] = &[
    "/system/fonts",
    "/system_ext/fonts",
    "/product/fonts",
    "/vendor/fonts",
    "/odm/fonts",
];

// Android gives product customizations precedence over system families.
#[cfg(target_os = "android")]
const FONT_CONFIGS: &[(&str, &str)] = &[
    ("/product/etc/fonts_customization.xml", "/product/fonts"),
    ("/system/etc/font_fallback.xml", "/system/fonts"),
    ("/system/etc/fonts.xml", "/system/fonts"),
    ("/system/etc/system_fonts.xml", "/system/fonts"),
];

const FALLBACK_SANS: &[&str] = &["Roboto", "Noto Sans", "Open Sans", "Droid Sans"];
const FALLBACK_SERIF: &[&str] = &["Noto Serif", "Droid Serif"];
const FALLBACK_MONOSPACE: &[&str] = &[
    "Roboto Mono",
    "Droid Sans Mono",
    "Noto Sans Mono",
    "Cutive Mono",
];
const FALLBACK_CURSIVE: &[&str] = &["Dancing Script", "Coming Soon"];

#[cfg(target_os = "android")]
pub(crate) fn load_system_fonts(db: &mut Database) {
    for dir in FONT_DIRS {
        db.load_fonts_dir(dir);
    }
    let configs: Vec<_> = FONT_CONFIGS
        .iter()
        .filter_map(|(config, dir)| std::fs::read_to_string(config).ok().map(|xml| (*dir, xml)))
        .collect();
    set_generic_families(db, configs.iter().map(|(dir, xml)| (*dir, xml.as_str())));
}

fn set_generic_families<'a>(
    db: &mut Database,
    configs: impl IntoIterator<Item = (&'a str, &'a str)>,
) {
    let configs: Vec<_> = configs
        .into_iter()
        .filter_map(|(dir, xml)| Document::parse(xml).ok().map(|document| (dir, document)))
        .collect();
    let resolve = |db: &Database, names: &[&str], fallback: &[&str]| {
        configs
            .iter()
            .find_map(|(dir, document)| {
                names
                    .iter()
                    .find_map(|name| configured_family(db, document, dir, name))
            })
            .or_else(|| {
                fallback
                    .iter()
                    .find(|name| {
                        db.faces()
                            .any(|face| face.families.iter().any(|(family, _)| family == **name))
                    })
                    .map(|name| name.to_string())
            })
    };
    let sans_serif = resolve(db, &["sans-serif"], FALLBACK_SANS);
    // usvg uses serif for SVG text whose requested font cannot be resolved.
    if let Some(family) = resolve(db, &["serif"], FALLBACK_SERIF).or_else(|| sans_serif.clone()) {
        db.set_serif_family(family);
    }
    if let Some(family) = sans_serif {
        db.set_sans_serif_family(family);
    }
    if let Some(family) = resolve(db, &["monospace"], FALLBACK_MONOSPACE) {
        db.set_monospace_family(family);
    }
    if let Some(family) = resolve(db, &["cursive", "casual"], FALLBACK_CURSIVE) {
        db.set_cursive_family(family);
    }
}

fn configured_family(
    db: &Database,
    document: &Document<'_>,
    dir: &str,
    name: &str,
) -> Option<String> {
    let root = document.root_element();
    let named_family = |name| {
        root.children().find(|node| {
            (node.has_tag_name("family") || node.has_tag_name("family-list"))
                && node.attribute("name") == Some(name)
        })
    };
    let family = named_family(name).or_else(|| {
        let target = root
            .children()
            .find(|node| node.has_tag_name("alias") && node.attribute("name") == Some(name))?
            .attribute("to")?;
        named_family(target)
    })?;
    family
        .descendants()
        .filter(|node| node.has_tag_name("family"))
        .find_map(|group| {
            let fonts = group.children().filter(|node| node.has_tag_name("font"));
            let is_regular = |font: &Node<'_, '_>| {
                font.attribute("weight").unwrap_or("400") == "400"
                    && font.attribute("style").unwrap_or("normal") == "normal"
            };
            fonts
                .clone()
                .filter(is_regular)
                .chain(fonts.filter(|font| !is_regular(font)))
                .find_map(|font| {
                    let file = font.text()?.trim();
                    if file.is_empty() {
                        return None;
                    }
                    let index = font
                        .attribute("index")
                        .and_then(|index| index.parse().ok())
                        .unwrap_or(0);
                    family_of_file(db, &Path::new(dir).join(file), index)
                })
        })
}

fn family_of_file(db: &Database, expected: &Path, index: u32) -> Option<String> {
    let canonical = expected.canonicalize().ok();
    let mut same_file_name = None;
    for face in db.faces().filter(|face| face.index == index) {
        let path = match &face.source {
            Source::File(path) | Source::SharedFile(path, _) => path,
            _ => continue,
        };
        let Some((name, _)) = face.families.first() else {
            continue;
        };
        if path == expected || canonical.as_ref() == Some(path) {
            return Some(name.clone());
        }
        if same_file_name.is_none() && path.file_name() == expected.file_name() {
            same_file_name = Some(name);
        }
    }
    same_file_name.cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use usvg::fontdb::{self, Family};

    fn face(db: &mut Database, path: &str, family: &str) {
        db.push_face_info(fontdb::FaceInfo {
            id: fontdb::ID::dummy(),
            source: Source::File(path.into()),
            index: 0,
            families: vec![(family.to_string(), fontdb::Language::English_UnitedStates)],
            post_script_name: String::new(),
            style: fontdb::Style::Normal,
            weight: fontdb::Weight::NORMAL,
            stretch: fontdb::Stretch::Normal,
            monospaced: false,
        });
    }

    #[test]
    fn product_families_and_modern_system_aliases_take_precedence() {
        const PRODUCT: &str = r#"<fonts-modification>
            <family-list customizationType="new-named-family" name="sans-serif">
                <family>
                    <font weight="100">ThinUI.ttf</font>
                    <font weight="400">UI.ttf</font>
                </family>
            </family-list>
        </fonts-modification>"#;
        const SYSTEM: &str = r#"<familyset>
            <family name="sans-serif"><font>UI.ttf</font></family>
            <family-list name="device-serif"><family><font>DeviceSerif.ttf</font></family></family-list>
            <alias name="serif" to="device-serif" />
        </familyset>"#;
        const LEGACY: &str = r#"<familyset>
            <family name="serif"><font>NotoSerif.ttf</font></family>
        </familyset>"#;
        let mut db = Database::new();
        face(&mut db, "/system/fonts/UI.ttf", "System UI");
        face(&mut db, "/product/fonts/ThinUI.ttf", "Thin Device UI");
        face(&mut db, "/product/fonts/UI.ttf", "Device UI");
        face(&mut db, "/system/fonts/DeviceSerif.ttf", "Device Serif");
        face(&mut db, "/system/fonts/NotoSerif.ttf", "Noto Serif");

        set_generic_families(
            &mut db,
            [
                ("/product/fonts", PRODUCT),
                ("/system/fonts", SYSTEM),
                ("/system/fonts", LEGACY),
            ],
        );

        assert_eq!(db.family_name(&Family::SansSerif), "Device UI");
        assert_eq!(db.family_name(&Family::Serif), "Device Serif");
    }

    #[test]
    fn missing_configuration_or_fonts_preserve_installed_fallbacks() {
        const LEGACY: &str = r#"<familyset>
            <family name="sans-serif"><font>Unavailable.ttf</font></family>
        </familyset>"#;
        let mut db = Database::new();
        face(&mut db, "/system/fonts/Roboto.ttf", "Roboto");
        face(&mut db, "/system/fonts/NotoSansMono.ttf", "Noto Sans Mono");

        set_generic_families(
            &mut db,
            [("/system/fonts", "<malformed"), ("/system/fonts", LEGACY)],
        );

        assert_eq!(db.family_name(&Family::SansSerif), "Roboto");
        assert_eq!(db.family_name(&Family::Serif), "Roboto");
        assert_eq!(db.family_name(&Family::Monospace), "Noto Sans Mono");
    }

    #[cfg(unix)]
    #[test]
    fn maps_a_symlink_to_a_font_loaded_from_disk() {
        const XML: &str = r#"<familyset>
            <family name="sans-serif"><font>DeviceSans.otf</font></family>
        </familyset>"#;
        let source = Path::new("assets/moz-bullet-font.otf")
            .canonicalize()
            .unwrap();
        let dir = std::env::temp_dir().join(format!("blitz-font-test-{}", std::process::id()));
        let link = dir.join("DeviceSans.otf");
        std::fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink(source, &link).unwrap();
        let mut db = Database::new();
        db.load_fonts_dir(&dir);
        let family = db.faces().next().unwrap().families[0].0.clone();

        set_generic_families(&mut db, [(dir.to_str().unwrap(), XML)]);

        std::fs::remove_file(link).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(db.family_name(&Family::SansSerif), family);
    }
}
