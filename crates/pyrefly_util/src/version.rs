/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::sync::LazyLock;

/// The version of this Pyrefly build.
///
/// On crates.io, Pyrefly `M.m.p` is published as `0.0.N` with `N = 1_000_000 * M + 1_000 * m + p`,
/// to signal that the library API is unstable. This value undoes that mapping, so that every build
/// of a release reports the same version.
pub static VERSION: LazyLock<String> =
    LazyLock::new(|| from_crate_version(env!("CARGO_PKG_VERSION")));

fn from_crate_version(version: &str) -> String {
    let Some(rest) = version.strip_prefix("0.0.") else {
        return version.to_owned();
    };
    let (n, pre) = rest.split_at(rest.find('-').unwrap_or(rest.len()));
    let n: u32 = n.parse().expect("crate version should be valid semver");
    format!("{}.{}.{}{pre}", n / 1_000_000, n / 1_000 % 1_000, n % 1_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_from_crate_version() {
        for (crate_version, version) in [
            ("1.6.0", "1.6.0"),
            ("1.6.0-dev.2", "1.6.0-dev.2"),
            ("0.0.1006000", "1.6.0"),
            ("0.0.1004001", "1.4.1"),
            ("0.0.1006000-dev.2", "1.6.0-dev.2"),
            ("0.0.2000012", "2.0.12"),
        ] {
            assert_eq!(from_crate_version(crate_version), version);
        }
    }
}
