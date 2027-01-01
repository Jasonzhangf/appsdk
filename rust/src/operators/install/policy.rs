// @chip:circuit-pure
//! Pure policy circuit for `appsdk install-assets` skill, chip, and multicall symlink installation.

use crate::config::MULTICALL_ARGV0;

// @table:config id=install.skills hit=all
pub(crate) const SKILLS: &[&str] = &[
    "appsdk-project-governance",
    "appsdk-migration",
    "appsdk-empirical-verification",
    "project-memory",
];

pub(crate) fn is_valid_skill_manifest(skill_md_len: u64) -> bool {
    skill_md_len > 0
}

pub(crate) fn is_valid_sealed_index(index_len: u64) -> bool {
    index_len > 0
}

pub(crate) fn is_symlink_target_self(link_name: &str, binary_name: &str) -> bool {
    link_name == binary_name
}

pub(crate) fn multicall_link_plan<'a>(
    include_links: bool,
) -> &'a [(&'static str, &'static [&'static str])] {
    include_links.then_some(MULTICALL_ARGV0).unwrap_or(&[])
}
