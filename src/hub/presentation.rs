//! Adapt only bundled templates. Project and user specifications remain literal.
use super::{CommandTemplate, SavedCommand};
use crate::locale::term;
use blueberry_cli::Shell;
use std::{collections::HashMap, sync::LazyLock};

static GUIDES: LazyLock<HashMap<&str, (&str, &str)>> = LazyLock::new(|| {
    include_str!("../../specs/guides.en.tsv")
        .lines()
        .map(|s| {
            let (id, text) = s.split_once('\t').expect("guide ID");
            (
                id,
                text.split_once('\t').expect("guide title and description"),
            )
        })
        .collect()
});

pub(super) fn translation(id: &str) -> Option<(&'static str, &'static str)> {
    GUIDES.get(id.strip_prefix("builtin:")?).copied()
}

#[derive(Clone, Copy)]
pub(crate) struct GuideView {
    shell: Shell,
    pub(super) english: bool,
}
impl GuideView {
    pub(crate) fn new(shell: Shell, english: bool) -> Self {
        Self { shell, english }
    }
    pub(super) fn adapt_shell(self, template: &mut CommandTemplate) -> bool {
        if self.shell.powershell() {
            return true;
        }
        if template.id == "builtin:git-worktree-select" {
            template.tokens = vec!["cd".into(), "--".into(), "{path}".into()];
        }
        !template.id.starts_with("builtin:ps-")
    }
    pub(super) fn translate(self, template: &mut CommandTemplate) {
        if !self.english {
            return;
        }
        let (title, description) = match translation(&template.id) {
            Some(text) => text,
            None => (term(&template.name), term(&template.description)),
        };
        // Keep the original search terms when displaying a translated title.
        let title = title.to_owned();
        template.description = description.to_owned();
        template
            .tags
            .push(std::mem::replace(&mut template.name, title));
        for field in &mut template.parameters {
            let label = field.label.strip_suffix("（可选）").unwrap_or(&field.label);
            field.label = term(label).to_owned();
        }
    }
    pub(super) fn actions(self) -> Vec<SavedCommand> {
        let mut rows = super::actions();
        if self.english {
            for row in &mut rows {
                row.tags.push(row.name.clone());
                row.name = term(&row.name).to_owned();
                row.description = term(&row.description).to_owned();
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::workflow_templates;

    #[test]
    fn all_guides_have_english_titles_descriptions_and_fields_without_changing_commands() {
        let templates = workflow_templates();
        assert_eq!(GUIDES.len(), templates.len());
        assert_eq!(
            GUIDES.len(),
            include_str!("../../specs/guides.en.tsv").lines().count()
        );
        let view = GuideView::new(Shell::Pwsh, true);
        for t in templates {
            assert!(translation(&t.id).is_some(), "{}", t.id);
            let mut copy = t.clone();
            view.translate(&mut copy);
            assert!(
                copy.name.is_ascii() && !copy.name.is_empty(),
                "{}",
                copy.name
            );
            assert!(
                copy.description.is_ascii() && !copy.description.is_empty(),
                "{}",
                copy.description
            );
            assert_eq!(t.preview(), copy.preview());
            assert_eq!(t.id, copy.id);
            for (a, b) in t.parameters.iter().zip(copy.parameters.iter()) {
                assert!(
                    !b.label.is_empty() && b.label.is_ascii(),
                    "{} {}",
                    t.id,
                    b.label
                );
                assert_eq!(a.name, b.name);
                assert_eq!(a.values, b.values);
                assert_eq!(a.default, b.default);
                assert_eq!(a.flag, b.flag);
            }
        }
    }
    #[test]
    fn worktrees_use_the_calling_shell_and_powershell_guides_do_not_crowd_unix_results() {
        for shell in [Shell::Pwsh, Shell::Bash, Shell::Zsh, Shell::Fish] {
            let view = GuideView::new(shell, true);
            let rows = super::super::builtins(view);
            assert_eq!(
                rows.iter().any(|r| r.command.starts_with("Get-ChildItem")),
                shell.powershell()
            );
            let t = rows
                .iter()
                .find(|r| r.name == "Open a Git worktree")
                .unwrap();
            assert_eq!(
                t.command,
                if shell.powershell() {
                    "Set-Location {path}"
                } else {
                    "cd -- {path}"
                }
            );
        }
    }
}
