//! Render the same frame as the foreground menu. ZLE exposes plain text and
//! character ranges, so its editable buffer never contains terminal escapes.
use super::*;
use std::fmt::Write as _;

pub(super) fn frame(
    config: &Config,
    rows: &Completion,
    selected: usize,
    s: &Snapshot,
    screen: (u16, u16),
    preview: &Snapshot,
) -> String {
    let lines = render(config, rows, selected, s, screen);
    let rendered = match s.shell {
        Shell::Zsh => zle(&lines, s.line.chars().count()),
        _ => terminal(&lines),
    };
    format!(
        "list\t{}\t{}\t{rendered}",
        preview.point(CursorUnit::Character),
        preview.line
    )
}

fn render(
    config: &Config,
    rows: &Completion,
    selected: usize,
    s: &Snapshot,
    (width, height): (u16, u16),
) -> Vec<String> {
    let ctx = if s.shell.powershell() {
        CommandIndex::default().input_context(&s.line, s.cursor)
    } else {
        blueberry_parser::posix::context(&s.line, s.cursor)
    };
    let mut frame = crate::menu::render_with_state(
        &rows.candidates,
        selected,
        &ctx.prefix,
        width.saturating_sub(2).clamp(4, 240),
        config,
        crate::menu::MenuState {
            command: &s.line,
            incomplete: rows.pending,
            argument_hint: Some(&rows.argument_hint),
            ..Default::default()
        },
        height.saturating_sub(4).clamp(1, 12) as usize,
    );
    if frame.has_status {
        let keys = &config.unix;
        let (details, hub, accept) = if config.english(&s.line) {
            ("Details", "Workbench", "Insert")
        } else {
            ("详情", "工作台", "填入")
        };
        let footer = format!(
            "{}/{} · Tab {accept} · {} {details} · {} {hub}",
            selected + 1,
            rows.candidates.len(),
            keys.trigger,
            keys.hub
        );
        if let Some(last) = frame.lines.last_mut() {
            *last = crate::menu::truncate_to_width(&footer, frame.width as usize);
        }
    }
    frame.lines
}

// Reserve rows before saving the cursor. IND scrolls at the bottom margin
// without losing the input column. Keep CR/LF, field separators and all
// untrusted controls out of the transport. The renderer sanitizes labels.
fn terminal(lines: &[String]) -> String {
    let height = lines.len();
    let mut display = format!("{height}\t");
    if height != 0 {
        display.push_str(&"\x1bD".repeat(height));
        let _ = write!(display, "\x1b[{height}A\x1b7\x1b[0m");
        for line in lines {
            display.push_str("\x1b[1B\x1b[1G\x1b[2K");
            display.push_str(line);
        }
        display.push_str("\x1b[0m\x1b8");
    }
    display
}

// xterm's cube jumps straight from 0 to 95. A linear 0..5 conversion
// made dark selection backgrounds much brighter than the other editors.
// Neutral shades also have a finer ramp of their own at indices 232..255.
fn indexed_color(rgb: [u8; 3]) -> u16 {
    let rgb = rgb.map(i32::from);
    let indices = rgb.map(|v| match v {
        0..=47 => 0,
        _ => 1 + (v - 75).max(0) / 40,
    });
    let cube = indices.map(|i| if i == 0 { 0 } else { 55 + 40 * i });
    let gray = ((rgb.iter().sum::<i32>() - 9) / 30).clamp(0, 23);
    let error = |color: [i32; 3]| {
        rgb.iter()
            .zip(color)
            .map(|(a, b)| (a - b).pow(2))
            .sum::<i32>()
    };
    if error([8 + 10 * gray; 3]) < error(cube) {
        (232 + gray) as u16
    } else {
        (16 + 36 * indices[0] + 6 * indices[1] + indices[2]) as u16
    }
}

fn style(sgr: &str) -> Option<String> {
    let mut codes = sgr.split(';');
    let mut attrs = vec![];
    while let Some(code) = codes.next() {
        match code {
            "1" => attrs.push("bold".to_owned()),
            "38" | "48" => {
                if codes.next()? != "2" {
                    return None;
                }
                // 256-colour cube also works on ZLE before 5.9.
                let n = indexed_color([
                    codes.next()?.parse().ok()?,
                    codes.next()?.parse().ok()?,
                    codes.next()?.parse().ok()?,
                ]);
                attrs.push(format!("{}={n}", if code == "38" { "fg" } else { "bg" }));
            }
            _ => return None,
        }
    }
    Some(attrs.join(","))
}

fn zle(lines: &[String], mut offset: usize) -> String {
    let mut text = String::new();
    let mut ranges = String::new();
    for line in lines {
        text.push('\t');
        offset += 1; // leading newline in POSTDISPLAY
        let mut attr = None;
        let mut rest = line.as_str();
        loop {
            let (part, next) = rest
                .split_once("\x1b[")
                .map_or((rest, None), |(s, n)| (s, Some(n)));
            let start = offset;
            text.push_str(part);
            offset += part.chars().count();
            if let Some(ref a) = attr
                && start < offset
            {
                let _ = write!(ranges, "P{start} {offset} {a};");
            }
            let Some((sgr, tail)) = next.and_then(|n| n.split_once('m')) else {
                break;
            };
            attr = style(sgr);
            rest = tail;
        }
    }
    format!("{}{text}", ranges.trim_end_matches(';'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn zle_uses_actual_cube_and_neutral_shades() {
        assert_eq!(super::indexed_color([38, 79, 120]), 24);
        assert_eq!(super::indexed_color([80; 3]), 239);
        assert_eq!(super::indexed_color([0; 3]), 16);
        assert_eq!(super::indexed_color([255; 3]), 231);
        assert!(super::style("38;2;256;0;0").is_none());
    }

    #[test]
    fn zle_styles_use_character_offsets_across_lines() {
        let packet = super::zle(
            &[
                "标".into(),
                "\x1b[38;2;255;255;255;48;2;0;0;255m› 项\x1b[0m".into(),
            ],
            0,
        );
        assert_eq!(packet, "P3 6 fg=231,bg=21\t标\t› 项");
    }
}
