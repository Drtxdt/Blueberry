use crossterm::{
    cursor::{Hide, Show},
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::io::{self, Write};

pub struct ScreenGuard {
    mouse: bool,
}
impl ScreenGuard {
    pub fn enter(mouse: bool) -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        if mouse {
            execute!(io::stdout(), EnterAlternateScreen, Hide, EnableMouseCapture)?
        } else {
            execute!(io::stdout(), EnterAlternateScreen, Hide)?
        }
        Ok(Self { mouse })
    }
}
impl Drop for ScreenGuard {
    fn drop(&mut self) {
        if self.mouse {
            let _ = execute!(
                io::stdout(),
                DisableMouseCapture,
                Show,
                LeaveAlternateScreen
            );
        } else {
            let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
        }
        let _ = terminal::disable_raw_mode();
        let _ = io::stdout().flush();
    }
}
pub fn fit(text: &str, width: usize) -> String {
    crate::menu::truncate_to_width(&crate::menu::sanitize_text(text), width)
}

/// A full-screen selector shares the editor's themed menu. Construct only
/// the visible window, even when history or the tool inventory is large.
pub struct ListScreen<'a> {
    pub title: &'a str,
    pub prompt: &'a str,
    pub notice: &'a str,
    pub help: &'a str,
}
impl ListScreen<'_> {
    pub fn draw(
        &self,
        settings: &crate::config::Config,
        query: &str,
        count: usize,
        selected: usize,
        item: impl Fn(usize) -> crate::model::Candidate,
    ) -> io::Result<()> {
        use crate::menu;
        let (cols, rows) = terminal::size().unwrap_or((100, 30));
        let width = cols.saturating_sub(1);
        let available = rows.saturating_sub(4) as usize;
        let limit = available
            .saturating_sub(if settings.ui.border == "none" { 0 } else { 2 })
            .max(1)
            .min(count);
        let start = selected.saturating_sub(limit / 2).min(count - limit);
        let items = (start..start + limit).map(item).collect::<Vec<_>>();
        let mut config = settings.clone();
        config.ui.width = width as usize;
        let frame = menu::panel(
            &items,
            Some(selected.saturating_sub(start)),
            query,
            width,
            available,
            &config,
        );
        let title = if count == 0 {
            self.title.to_owned()
        } else {
            format!("{} · {}/{}", self.title, selected + 1, count)
        };
        let prompt = if query.is_empty() { self.prompt } else { query };
        draw_screen(
            &title,
            &format!("搜索：{prompt}"),
            &frame,
            self.notice,
            self.help,
            cols,
            rows,
        )
    }
}

pub fn write_frame(
    out: &mut impl Write,
    top: u16,
    frame: &crate::menu::MenuFrame,
) -> io::Result<()> {
    for (index, row) in frame.lines.iter().enumerate() {
        crossterm::queue!(out, crossterm::cursor::MoveTo(0, top + index as u16))?;
        write!(out, "{row}\x1b[0m")?;
    }
    Ok(())
}

pub fn draw_screen(
    title: &str,
    subtitle: &str,
    frame: &crate::menu::MenuFrame,
    notice: &str,
    help: &str,
    cols: u16,
    rows: u16,
) -> io::Result<()> {
    use crossterm::{
        cursor::MoveTo,
        queue,
        terminal::{Clear, ClearType},
    };
    let mut out = io::stdout().lock();
    let width = cols.saturating_sub(1) as usize;
    write!(out, "\x1b[?2026h")?;
    queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;
    for (y, text) in [(0, title), (1, subtitle)] {
        if y < rows {
            queue!(out, MoveTo(0, y))?;
            write!(out, "{}", fit(text, width))?;
        }
    }
    if frame.lines.is_empty() && rows > 4 {
        queue!(out, MoveTo(0, 2))?;
        write!(out, "{}", fit("没有匹配项，试试缩短搜索词", width))?;
    }
    write_frame(&mut out, 2, frame)?;
    if rows >= 4 {
        queue!(out, MoveTo(0, rows - 2))?;
        write!(out, "{}", fit(notice, width))?;
        queue!(out, MoveTo(0, rows - 1))?;
        write!(out, "{}", fit(help, width))?;
    }
    write!(out, "\x1b[?2026l")?;
    out.flush()
}
