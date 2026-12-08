//! Parsers for each manager's output.
//!
//! These are deliberately tolerant: package managers change their human-readable output between
//! minor versions, and Nexa drives the *machine* formats where one exists (`dpkg-query -f`, `rpm
//! -qa --qf`). Where none exists the parser looks for the fields Nexa needs, skips lines it does
//! not recognise, and never panics on a line it has not seen before.
//!
//! Every parser has a test with output shaped like the real thing, and the tests mark which parts
//! are transcripts from a real machine and which are reconstructions. None of them is presented as
//! an integration test.

use nexa_backend::SystemPackage;

use crate::manager::Listing;

/// Parse a listing into packages.
#[must_use]
pub fn parse_listing(text: &str, listing: Listing) -> Vec<SystemPackage> {
    match listing {
        Listing::TabSeparated => text.lines().filter_map(parse_tab_line).collect(),
        Listing::SpaceSeparated => text.lines().filter_map(parse_space_line).collect(),
        Listing::Delimited(delimiter) => text
            .lines()
            .filter_map(|line| parse_delimited_line(line, delimiter))
            .collect(),
    }
}

/// `name<TAB>version[<TAB>architecture]`, as `dpkg-query -f` and `rpm -qa --qf` produce it.
fn parse_tab_line(line: &str) -> Option<SystemPackage> {
    let mut fields = line.trim_end().split('\t');
    let name = fields.next()?.trim();
    if name.is_empty() || name.starts_with('#') {
        return None;
    }
    let version = fields.next().map(str::trim).filter(|v| !v.is_empty());
    let rest = fields.next().map(str::trim).filter(|f| !f.is_empty());
    // dpkg-query's fourth field is a status word; only `installed` counts as installed, and a
    // package the user removed but whose config remains is not something to report as present.
    let status = fields.next().map(str::trim);
    if let Some(status) = status {
        if status != "installed" && !status.is_empty() {
            return None;
        }
    }
    Some(SystemPackage {
        name: name.to_string(),
        version: version.map(ToString::to_string),
        architecture: rest
            .filter(|field| looks_like_architecture(field))
            .map(ToString::to_string),
        summary: rest
            .filter(|field| !looks_like_architecture(field))
            .map(ToString::to_string),
        installed: true,
        origin: None,
    })
}

/// Whether a field is an architecture name.
///
/// A closed list on purpose. `128.0-1.1` contains a hyphen and would pass any structural guess, and
/// guessing by shape is how a version gets reported as an architecture.
fn looks_like_architecture(field: &str) -> bool {
    const KNOWN: [&str; 18] = [
        "amd64", "arm64", "i386", "i686", "armhf", "armel", "armv7", "ppc64el", "ppc64le", "s390x",
        "riscv64", "x86_64", "aarch64", "x86", "noarch", "all", "any", "source",
    ];
    KNOWN.contains(&field)
}

/// One `name-version` per line, as `apk info -v` and `apk search` produce it.
///
/// A `category/name` token (portage's `qlist -I`) is split at the slash and carries no version.
fn parse_space_line(line: &str) -> Option<SystemPackage> {
    let line = line.trim().trim_start_matches("[-] ").trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
        return None;
    }
    let token = line.split_whitespace().next()?;
    let (name, version) = match token.rsplit_once('/') {
        Some((category, name)) if !name.is_empty() => (format!("{category}/{name}"), None),
        _ => split_name_version(token),
    };
    if name.is_empty() {
        return None;
    }
    Some(SystemPackage {
        name,
        version,
        architecture: None,
        summary: None,
        installed: true,
        origin: None,
    })
}

/// zypper's `|`-separated rows, including the header and separator rows it prints.
///
/// zypper's column order differs between `search` and `packages --installed`, and the status
/// column is sometimes `i`, sometimes `v`, sometimes blank. Rather than encode one layout, the
/// parser finds the *name* as the first non-status column and the *version* as the first value that
/// looks like one, which is stable across zypper's several tables.
fn parse_delimited_line(line: &str, separator: char) -> Option<SystemPackage> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('-') || line.starts_with('+') {
        return None;
    }
    if separator == ' ' {
        // pacman's `-Q`: `name version`.
        let mut fields = line.split_whitespace();
        let name = fields.next()?;
        if name.is_empty() || name == "Name" {
            return None;
        }
        return Some(SystemPackage {
            name: name.to_string(),
            version: fields
                .next()
                .filter(|v| !v.is_empty())
                .map(ToString::to_string),
            architecture: None,
            summary: None,
            installed: true,
            origin: None,
        });
    }
    let fields: Vec<&str> = line
        .split(separator)
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .collect();
    if fields.len() < 2 {
        return None;
    }
    // zypper's first column carries the status; drop it when it is one of the status markers.
    let status = fields.first().copied()?;
    let (installed, columns) = match status {
        "i" => (true, fields.get(1..).unwrap_or_default()),
        "v" => (true, fields.get(1..).unwrap_or_default()),
        "-" => (false, fields.get(1..).unwrap_or_default()),
        "Name" | "S" => return None,
        _ => (false, fields.as_slice()),
    };
    let name = columns.first()?;
    if name.is_empty() || *name == "Name" || name.chars().all(|c| c == '-' || c == '+') {
        return None;
    }
    let version = columns
        .iter()
        .skip(1)
        .find(|field| looks_like_version(field))
        .map(|field| (*field).to_string());
    let architecture = columns
        .iter()
        .skip(1)
        .find(|field| looks_like_architecture(field))
        .map(|field| (*field).to_string());
    let origin = columns
        .last()
        .filter(|field| *field != name)
        .map(|field| (*field).to_string());
    Some(SystemPackage {
        name: (*name).to_string(),
        version,
        architecture,
        summary: None,
        installed,
        origin,
    })
}

/// A value that looks like a package version rather than a type or a repository name.
fn looks_like_version(field: &str) -> bool {
    field
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        && field.chars().any(|c| c == '.' || c == '-' || c == '_')
}

/// Split `name-version` at the last `-` that is followed by a digit, which is how apk and xbps
/// encode their records.
fn split_name_version(spec: &str) -> (String, Option<String>) {
    let bytes = spec.as_bytes();
    for index in (1..bytes.len()).rev() {
        if bytes.get(index) != Some(&b'-') {
            continue;
        }
        let rest = spec.get(index + 1..).unwrap_or_default();
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return (
                spec.get(..index).unwrap_or_default().to_string(),
                Some(rest.to_string()),
            );
        }
    }
    (spec.to_string(), None)
}

/// Parse `apt-cache search` output: `name - summary`.
#[must_use]
pub fn parse_apt_search(text: &str) -> Vec<SystemPackage> {
    text.lines()
        .filter_map(|line| {
            let (name, summary) = line.split_once(" - ")?;
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            Some(SystemPackage {
                name: name.to_string(),
                version: None,
                architecture: None,
                summary: Some(summary.trim().to_string()),
                installed: false,
                origin: None,
            })
        })
        .collect()
}

/// Parse `apt-cache show` into one package: the first deb822 stanza describes the candidate.
#[must_use]
pub fn parse_deb822(text: &str) -> Option<SystemPackage> {
    let mut package = SystemPackage::named("");
    let mut seen_name = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            if seen_name {
                break;
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key {
            "Package" => {
                package.name = value.to_string();
                seen_name = true;
            }
            "Version" if package.version.is_none() => package.version = Some(value.to_string()),
            "Architecture" if package.architecture.is_none() => {
                package.architecture = Some(value.to_string());
            }
            "Description" if package.summary.is_none() => {
                package.summary = Some(value.to_string());
            }
            _ => {}
        }
    }
    if package.name.is_empty() {
        None
    } else {
        Some(package)
    }
}

/// Parse pacman's `-Si`/`-Ss` output: `Key : value` blocks, packages separated by a blank line.
#[must_use]
pub fn parse_pacman(text: &str) -> Vec<SystemPackage> {
    let mut packages = Vec::new();
    let mut current = SystemPackage::named("");
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.name.is_empty() {
                packages.push(current);
                current = SystemPackage::named("");
            }
            continue;
        }
        // `-Ss` prints `repo/name version [installed]` rather than key/value pairs.
        if !line.contains(':') {
            if let Some((repo, rest)) = line.split_once('/') {
                let mut fields = rest.split_whitespace();
                if let Some(name) = fields.next() {
                    packages.push(SystemPackage {
                        name: name.to_string(),
                        version: fields.next().map(ToString::to_string),
                        architecture: None,
                        summary: None,
                        installed: line.contains("[installed]"),
                        origin: Some(repo.to_string()),
                    });
                }
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            match key.trim() {
                "Name" => current.name = value.to_string(),
                "Version" if current.version.is_none() => current.version = Some(value.to_string()),
                "Architecture" if current.architecture.is_none() => {
                    current.architecture = Some(value.to_string());
                }
                "Description" if current.summary.is_none() => {
                    current.summary = Some(value.to_string());
                }
                "Repository" => current.origin = Some(value.to_string()),
                _ => {}
            }
        }
    }
    if !current.name.is_empty() {
        packages.push(current);
    }
    packages
}

/// Parse `apk info -a` output: a `name-version` header line, then `key: value` lines.
#[must_use]
pub fn parse_apk(text: &str) -> Vec<SystemPackage> {
    let mut packages: Vec<SystemPackage> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("WARNING")
            || line.starts_with("fetch ")
            || line.starts_with('[')
        {
            continue;
        }
        if let Some((key, value)) = line.split_once(": ") {
            if key == "description" {
                if let Some(package) = packages.last_mut() {
                    if package.summary.is_none() {
                        package.summary = Some(value.trim().to_string());
                    }
                }
            }
            continue;
        }
        if line.contains(' ') {
            continue;
        }
        let (name, version) = split_name_version(line);
        if !name.is_empty() {
            packages.push(SystemPackage {
                name,
                version,
                architecture: None,
                summary: None,
                installed: true,
                origin: None,
            });
        }
    }
    packages
}

/// Parse `apk search` output: one `name-version` per line, nothing installed.
#[must_use]
pub fn parse_apk_search(text: &str) -> Vec<SystemPackage> {
    parse_listing(text, Listing::SpaceSeparated)
        .into_iter()
        .map(|package| SystemPackage {
            installed: false,
            ..package
        })
        .collect()
}

/// Parse `xbps-query -l` and `-Rs` output: `[-] name-version_1  description`.
///
/// xbps marks installed packages with a leading `[-]` on the host and `[*]` when a newer version is
/// available; any other line is a search result that is not installed.
#[must_use]
pub fn parse_xbps(text: &str) -> Vec<SystemPackage> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let (installed, rest) = if let Some(rest) = line.strip_prefix("[-] ") {
                (true, rest)
            } else if let Some(rest) = line.strip_prefix("[*] ") {
                (true, rest)
            } else {
                (false, line)
            };
            let mut fields = rest.split_whitespace();
            let spec = fields.next()?;
            let (name, version) = split_xbps_spec(spec);
            if name.is_empty() {
                return None;
            }
            Some(SystemPackage {
                name,
                version,
                architecture: None,
                summary: Some(fields.collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty()),
                installed,
                origin: None,
            })
        })
        .collect()
}

/// `name-version_1`: xbps appends a revision after an underscore.
fn split_xbps_spec(spec: &str) -> (String, Option<String>) {
    let (base, revision) = match spec.rsplit_once('_') {
        Some((base, revision)) => (base, Some(revision)),
        None => (spec, None),
    };
    let (name, version) = split_name_version(base);
    let version = match (version, revision) {
        (Some(version), Some(revision)) => Some(format!("{version}_{revision}")),
        (version, _) => version,
    };
    (name, version)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;

    #[test]
    fn dpkg_query_with_a_status_field_reports_only_installed_packages() {
        // Shaped like `dpkg-query -W -f='${binary:Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n'`.
        let text = "\
bash\t5.2.15-2+b7\tamd64\tinstalled
zlib1g:amd64\t1:1.3.dfsg-3\tamd64\tinstalled
old-thing\t1.0\tamd64\tconfig-files
";
        let packages = parse_listing(text, Listing::TabSeparated);
        assert_eq!(packages.len(), 2, "{packages:?}");
        assert_eq!(packages[0].name, "bash");
        assert_eq!(packages[0].version.as_deref(), Some("5.2.15-2+b7"));
        assert_eq!(packages[0].architecture.as_deref(), Some("amd64"));
    }

    #[test]
    fn rpm_queryformat_output() {
        // Shaped like `rpm -qa --qf '%{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n'`.
        let text = "firefox\t128.0-1.fc40\tx86_64\nfilesystem\t3.18-8.fc40\tx86_64\n";
        let packages = parse_listing(text, Listing::TabSeparated);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "firefox");
        assert_eq!(packages[0].architecture.as_deref(), Some("x86_64"));
    }

    #[test]
    fn qlist_category_names_are_kept_whole() {
        let text = "app-editors/vim\nsys-libs/glibc\n";
        let packages = parse_listing(text, Listing::SpaceSeparated);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "app-editors/vim");
        assert!(packages[0].version.is_none());
    }

    #[test]
    fn a_tab_line_without_a_version_is_still_a_package() {
        let packages = parse_listing("only-name\n", Listing::TabSeparated);
        assert_eq!(packages.len(), 1);
        assert!(packages[0].version.is_none());
    }

    #[test]
    fn apt_search_output() {
        let text = "\
firefox-esr - Mozilla Firefox web browser - Extended Support Release (ESR)
vim - Vi IMproved - enhanced vi editor
This line has no separator
";
        let packages = parse_apt_search(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "firefox-esr");
        assert!(
            packages[0]
                .summary
                .as_deref()
                .unwrap()
                .starts_with("Mozilla Firefox")
        );
    }

    #[test]
    fn deb822_show_prefers_the_first_stanza() {
        let text = "\
Package: curl
Version: 8.5.0-2
Architecture: amd64
Description: command line tool for transferring data with URL syntax

Package: curl
Version: 8.4.0-2
Architecture: amd64
";
        let package = parse_deb822(text).unwrap();
        assert_eq!(package.version.as_deref(), Some("8.5.0-2"));
    }

    #[test]
    fn deb822_without_a_package_field_is_none() {
        assert!(parse_deb822("Version: 1\n").is_none());
    }

    #[test]
    fn pacman_q_lists_name_and_version() {
        // `pacman -Q`.
        let text = "bash 5.2.037-1\nglibc 2.40+r16+gaa533d58ff-2\nlinux 6.10.10.arch1-1\n";
        let packages = parse_listing(text, Listing::Delimited(' '));
        assert_eq!(packages.len(), 3);
        assert_eq!(packages[0].name, "bash");
        assert_eq!(packages[0].version.as_deref(), Some("5.2.037-1"));
    }

    #[test]
    fn pacman_info_blocks() {
        let text = "\
Name            : bash
Version         : 5.2.037-1
Architecture    : x86_64
Description     : The GNU Bourne Again shell
Repository      : core

Name            : vim
Version         : 9.1.0000-1
";
        let packages = parse_pacman(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "bash");
        assert_eq!(packages[0].origin.as_deref(), Some("core"));
    }

    #[test]
    fn pacman_search_rows() {
        let text = "\
extra/thunderbird 128.1.0-1
    Standalone mail and news reader

core/vim 9.1.0000-1 [installed]
    Vi Improved, a highly configurable text editor
";
        let packages = parse_pacman(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "thunderbird");
        assert_eq!(packages[1].name, "vim");
        assert!(packages[1].installed);
        assert_eq!(packages[1].origin.as_deref(), Some("core"));
    }

    #[test]
    fn apk_info_splits_name_and_version() {
        let text = "\
musl-1.2.5-r1
description: the musl c library (libc) implementation
";
        let packages = parse_apk(text);
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].name, "musl");
        assert_eq!(packages[0].version.as_deref(), Some("1.2.5-r1"));
        assert_eq!(
            packages[0].summary.as_deref(),
            Some("the musl c library (libc) implementation")
        );
    }

    #[test]
    fn apk_search_output() {
        let text = "vim-9.1.0000-r0\nvim-doc-9.1.0000-r0\n";
        let packages = parse_apk_search(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "vim");
        assert_eq!(packages[1].name, "vim-doc");
    }

    #[test]
    fn xbps_search_marks_installed_packages() {
        let text = "\
[-] bash-5.2.037_1 GNU Bourne Again Shell
vim-9.1.0000_1 Vi Improved
";
        let packages = parse_xbps(text);
        assert_eq!(packages.len(), 2, "{packages:?}");
        assert_eq!(packages[0].name, "bash");
        assert!(packages[0].installed);
        assert_eq!(packages[1].name, "vim");
        assert!(!packages[1].installed);
        assert_eq!(packages[1].summary.as_deref(), Some("Vi Improved"));
    }

    #[test]
    fn xbps_listing() {
        let text = "\
[-] bash-5.2.037_1 GNU Bourne Again Shell
[-] glibc-2.39_7 The GNU C Library
";
        let packages = parse_xbps(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "bash");
        assert_eq!(packages[0].version.as_deref(), Some("5.2.037_1"));
        assert!(packages[0].installed);
    }

    #[test]
    fn zypper_rows_have_a_status_column() {
        let text = "\
S  | Name            | Type    | Version      | Arch   | Repository
---+-----------------+---------+--------------+--------+-----------
i  | firefox         | package | 128.0-1.1    | x86_64 | Main Repository
v  | firefox-esr     | package | 115.0-1.1    | x86_64 | Update
";
        let packages = parse_listing(text, Listing::Delimited('|'));
        assert_eq!(packages.len(), 2, "{packages:?}");
        assert_eq!(packages[0].name, "firefox");
        // The version column is found by shape, not by position, because zypper's column order
        // differs between `search` and `packages --installed`.
        assert_eq!(packages[0].version.as_deref(), Some("128.0-1.1"));
        assert_eq!(packages[0].architecture.as_deref(), Some("x86_64"));
        assert!(packages[0].installed);
        assert_eq!(packages[1].name, "firefox-esr");
        assert!(packages[1].installed);
    }

    #[test]
    fn a_garbage_line_never_panics_a_parser() {
        let junk = "???\n\t\t\n| | |\n- - -\n\0\0\0\n";
        for listing in [
            Listing::TabSeparated,
            Listing::SpaceSeparated,
            Listing::Delimited('|'),
            Listing::Delimited(' '),
        ] {
            let _ = parse_listing(junk, listing);
        }
        let _ = parse_apt_search(junk);
        let _ = parse_deb822(junk);
        let _ = parse_pacman(junk);
        let _ = parse_apk(junk);
        let _ = parse_apk_search(junk);
        let _ = parse_xbps(junk);
    }
}
