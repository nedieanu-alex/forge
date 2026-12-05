#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    Esc,
    Csi,
    Str,
    StrEsc,
    Skip,
}

pub fn plain_lines(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut returned = false;
    let mut mode = Mode::Text;
    for c in text.chars() {
        let mut current = Some(c);
        while let Some(c) = current.take() {
            match mode {
                Mode::Text => match c {
                    '\u{1b}' => mode = Mode::Esc,
                    '\u{9b}' => mode = Mode::Csi,
                    '\n' => {
                        lines.push(line.trim_end().to_owned());
                        line.clear();
                        returned = false;
                    }
                    '\r' => returned = true,
                    '\u{8}' => {
                        line.pop();
                    }
                    c if c == '\t' || !c.is_control() => {
                        if returned {
                            line.clear();
                            returned = false;
                        }
                        line.push(if c == '\t' { ' ' } else { c });
                    }
                    _ => {}
                },
                Mode::Esc => {
                    mode = match c {
                        '[' => Mode::Csi,
                        ']' | 'P' | 'X' | '^' | '_' => Mode::Str,
                        ' '..='/' => Mode::Skip,
                        _ => Mode::Text,
                    };
                }
                Mode::Skip => mode = Mode::Text,
                Mode::Csi => {
                    if ('@'..='~').contains(&c) {
                        mode = Mode::Text;
                    }
                }
                Mode::Str => match c {
                    '\u{7}' | '\u{9c}' => mode = Mode::Text,
                    '\u{1b}' => mode = Mode::StrEsc,
                    _ => {}
                },
                Mode::StrEsc => {
                    if c == '\\' {
                        mode = Mode::Text;
                    } else {
                        mode = Mode::Esc;
                        current = Some(c);
                    }
                }
            }
        }
    }
    if !line.trim().is_empty() {
        lines.push(line.trim_end().to_owned());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_strips_csi_osc_and_keeps_the_last_carriage_return_segment() {
        let raw = b"\x1b[1;31merror\x1b[0m: boom\r\n\
            \x1b]0;window title\x07\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\r\n\
            downloading 10%\rdownloading 55%\rdownloading 100%\r\n\
            \x1b(Bcharset\x1b[2K\x1b[?25lend\r\n\
            typo\x08\x08po\r\n\
            tail without newline   ";
        assert_eq!(
            plain_lines(raw),
            [
                "error: boom",
                "link",
                "downloading 100%",
                "charsetend",
                "typo",
                "tail without newline"
            ]
        );
    }

    #[test]
    fn ansi_survives_cut_sequences_and_invalid_utf8() {
        assert_eq!(plain_lines(b"ok\x1b[3"), ["ok"]);
        assert_eq!(plain_lines(b"a\xff\xfeb\n"), ["a\u{fffd}\u{fffd}b"]);
        assert_eq!(plain_lines(b"\x1bc\x1b]0;never ends"), Vec::<String>::new());
        assert_eq!(plain_lines(b""), Vec::<String>::new());
    }
}
