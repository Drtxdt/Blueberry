//! A menu owns a snapshot, not the terminal. Adapters recheck its identity
//! before applying the edit to their native line editor.
use crate::{command::TextEdit, model::Replacement};
use anyhow::{Context, Result, ensure};
use blueberry_cli::Shell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorUnit {
    Byte,
    Character,
    Utf16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub revision: u64,
    pub line: String,
    pub cursor: usize,
    pub shell: Shell,
}

impl Snapshot {
    pub fn new(
        shell: Shell,
        revision: u64,
        line: String,
        point: usize,
        unit: CursorUnit,
    ) -> Result<Self> {
        ensure!(
            line.len() <= 32768 && !line.contains('\0'),
            "Invalid editor buffer"
        );
        let cursor = match unit {
            CursorUnit::Byte => point,
            CursorUnit::Character if point == line.chars().count() => line.len(),
            CursorUnit::Character => {
                line.char_indices()
                    .nth(point)
                    .context("Invalid character offset")?
                    .0
            }
            CursorUnit::Utf16 => {
                crate::protocol::utf16_to_byte(&line, point).context("Invalid UTF-16 offset")?
            }
        };
        ensure!(line.is_char_boundary(cursor), "Invalid byte offset");
        Ok(Self {
            shell,
            revision,
            line,
            cursor,
        })
    }
    pub fn point(&self, unit: CursorUnit) -> usize {
        match unit {
            CursorUnit::Byte => self.cursor,
            CursorUnit::Character => self.line[..self.cursor].chars().count(),
            CursorUnit::Utf16 => self.line[..self.cursor].encode_utf16().count(),
        }
    }
    pub fn accept(&self, live: &Self, range: Replacement, text: &str) -> Result<Self> {
        ensure!(live == self, "Editor buffer changed");
        ensure!(
            !text.chars().any(char::is_control),
            "Unsafe terminal control character"
        );
        let edit = TextEdit {
            range,
            text: text.into(),
        };
        let line = edit.apply(&self.line)?;
        Self::new(
            self.shell,
            self.revision.wrapping_add(1),
            line,
            range.start + text.len(),
            CursorUnit::Byte,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_revision_are_checked_before_replacement() {
        let line = "中😀 git sw | tail";
        let s = Snapshot::new(Shell::Zsh, 7, line.into(), 9, CursorUnit::Character).unwrap();
        assert_eq!(s.point(CursorUnit::Utf16), 10);
        assert_eq!(&s.line[s.cursor..], " | tail");
        assert!(Snapshot::new(Shell::Pwsh, 7, line.into(), 2, CursorUnit::Utf16).is_err());
        assert!(Snapshot::new(Shell::Bash, 7, line.into(), 1, CursorUnit::Byte).is_err());
        let range = Replacement {
            start: s.cursor - 2,
            end: s.cursor,
        };
        let r = s.accept(&s, range, "switch").unwrap();
        assert_eq!(r.line, "中😀 git switch | tail");
        assert!(s.accept(&r, range, "bad").is_err());
        assert!(s.accept(&s, range, "\r").is_err());
        for other in [
            Snapshot {
                revision: 8,
                ..s.clone()
            },
            Snapshot {
                cursor: 0,
                ..s.clone()
            },
        ] {
            assert!(s.accept(&other, range, "bad").is_err());
        }
    }
}
