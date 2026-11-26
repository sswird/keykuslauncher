//! Looks at a profile's mods before launch and catches the certain failures early.

use crate::mods::{Family, JarInfo};
use crate::store::Loader;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Issue {
    WrongLoader { file: String, name: String, made_for: String },
    Duplicate { name: String, keep: String, extra: String },
    MissingDep { file: String, name: String, dep: String },
}

/// Ids satisfied by the game or the loader itself.
fn is_builtin(id: &str) -> bool {
    matches!(
        id,
        "minecraft" | "java" | "fabricloader" | "quilt_loader" | "quiltloader" | "forge" | "neoforge" | "fml"
            | "javafml" | "lowcodefml" | "mclanguage" | "mixinextras" | "mixin"
    )
}

fn accepts(loader: Loader, game: &str, family: Family) -> bool {
    match loader {
        Loader::Vanilla => false,
        Loader::Fabric => family == Family::Fabric,
        Loader::Quilt => matches!(family, Family::Quilt | Family::Fabric),
        Loader::Forge => family == Family::Forge,
        Loader::NeoForge => family == Family::NeoForge || (family == Family::Forge && neoforge_reads_mods_toml(game)),
    }
}

/// NeoForge renamed its metadata file in 1.20.5; earlier versions still read Forge's.
fn neoforge_reads_mods_toml(game: &str) -> bool {
    let parts: Vec<u32> = game.split('.').filter_map(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [1, minor, patch] => *minor < 20 || (*minor == 20 && *patch < 5),
        [1, minor] => *minor < 20,
        _ => false,
    }
}

fn family_name(family: Family) -> &'static str {
    match family {
        Family::Fabric => "Fabric",
        Family::Quilt => "Quilt",
        Family::Forge => "Forge",
        Family::NeoForge => "NeoForge",
    }
}

/// `jars` holds every enabled jar as (file name, parsed metadata).
pub fn check(jars: &[(String, JarInfo)], loader: Loader, game: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    if loader == Loader::Vanilla {
        return issues;
    }

    // Only jars this loader will actually read take part in the remaining checks.
    let mut usable = Vec::new();
    for (file, info) in jars {
        if info.metas.is_empty() {
            continue;
        }
        match info.metas.iter().filter(|m| accepts(loader, game, m.family)).min_by_key(|m| m.family != preferred(loader)) {
            Some(meta) => usable.push((file, meta)),
            None => issues.push(Issue::WrongLoader {
                file: file.clone(),
                name: info.metas[0].name.clone(),
                made_for: family_name(info.metas[0].family).to_string(),
            }),
        }
    }

    let mut first_with_id: HashMap<&str, &String> = HashMap::new();
    for (file, meta) in &usable {
        if meta.id.is_empty() {
            continue;
        }
        match first_with_id.get(meta.id.as_str()) {
            Some(keep) => issues.push(Issue::Duplicate { name: meta.name.clone(), keep: (*keep).clone(), extra: (*file).clone() }),
            None => {
                first_with_id.insert(&meta.id, file);
            }
        }
    }

    let mut present: HashSet<&str> = HashSet::new();
    for (_, meta) in &usable {
        present.insert(&meta.id);
        present.extend(meta.provides.iter().map(String::as_str));
    }
    for (file, meta) in &usable {
        for dep in &meta.depends {
            if !is_builtin(dep) && !present.contains(dep.as_str()) {
                issues.push(Issue::MissingDep { file: (*file).clone(), name: meta.name.clone(), dep: dep.clone() });
            }
        }
    }
    issues
}

fn preferred(loader: Loader) -> Family {
    match loader {
        Loader::Quilt => Family::Quilt,
        Loader::NeoForge => Family::NeoForge,
        Loader::Forge => Family::Forge,
        _ => Family::Fabric,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::ModMeta;

    fn jar(file: &str, family: Family, id: &str, depends: &[&str], provides: &[&str]) -> (String, JarInfo) {
        (file.to_string(), JarInfo {
            metas: vec![ModMeta {
                family,
                id: id.into(),
                name: id.to_uppercase(),
                version: "1".into(),
                depends: depends.iter().map(|s| s.to_string()).collect(),
                provides: provides.iter().map(|s| s.to_string()).collect(),
            }],
        })
    }

    #[test]
    fn forge_mod_in_fabric_profile() {
        let issues = check(&[jar("a.jar", Family::Forge, "a", &[], &[])], Loader::Fabric, "1.21.1");
        assert_eq!(issues, vec![Issue::WrongLoader { file: "a.jar".into(), name: "A".into(), made_for: "Forge".into() }]);
    }

    #[test]
    fn quilt_accepts_fabric_mods() {
        assert!(check(&[jar("a.jar", Family::Fabric, "a", &[], &[])], Loader::Quilt, "1.21.1").is_empty());
    }

    #[test]
    fn neoforge_accepts_forge_metadata_only_on_old_versions() {
        assert!(check(&[jar("a.jar", Family::Forge, "a", &[], &[])], Loader::NeoForge, "1.20.1").is_empty());
        assert_eq!(check(&[jar("a.jar", Family::Forge, "a", &[], &[])], Loader::NeoForge, "1.21.1").len(), 1);
    }

    #[test]
    fn duplicate_ids_are_reported() {
        let jars = [jar("a1.jar", Family::Fabric, "a", &[], &[]), jar("a2.jar", Family::Fabric, "a", &[], &[])];
        assert_eq!(
            check(&jars, Loader::Fabric, "1.21.1"),
            vec![Issue::Duplicate { name: "A".into(), keep: "a1.jar".into(), extra: "a2.jar".into() }]
        );
    }

    #[test]
    fn missing_dependency() {
        let issues = check(&[jar("a.jar", Family::Fabric, "a", &["fabric-api", "minecraft"], &[])], Loader::Fabric, "1.21.1");
        assert_eq!(issues, vec![Issue::MissingDep { file: "a.jar".into(), name: "A".into(), dep: "fabric-api".into() }]);
    }

    #[test]
    fn provided_ids_satisfy_dependencies() {
        let jars = [
            jar("a.jar", Family::Fabric, "a", &["fabric-screen-api-v1"], &[]),
            jar("api.jar", Family::Fabric, "fabric-api", &[], &["fabric-screen-api-v1"]),
        ];
        assert!(check(&jars, Loader::Fabric, "1.21.1").is_empty());
    }

    #[test]
    fn multi_loader_jar_uses_matching_metadata() {
        let (file, mut info) = jar("a.jar", Family::Forge, "a", &["forge-only"], &[]);
        info.metas.push(ModMeta { family: Family::Fabric, id: "a".into(), name: "A".into(), version: "1".into(), depends: vec![], provides: vec![] });
        assert!(check(&[(file, info)], Loader::Fabric, "1.21.1").is_empty());
    }

    #[test]
    fn unknown_jars_are_left_alone() {
        assert!(check(&[("lib.jar".to_string(), JarInfo::default())], Loader::Fabric, "1.21.1").is_empty());
    }

    #[test]
    fn vanilla_has_nothing_to_check() {
        assert!(check(&[jar("a.jar", Family::Forge, "a", &[], &[])], Loader::Vanilla, "1.21.1").is_empty());
    }
}
