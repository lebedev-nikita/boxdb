pub const INDENT: usize = 4;

#[derive(Clone, Debug)]
pub enum Doc {
    Empty,
    Text(String),
    HardLine,
    SoftLine,
    SoftLineOrSpace,
    Indent(Box<Doc>),
    Group(Box<Doc>),
    LineSuffix { doc: Box<Doc>, breaks: bool },
    Concat(Vec<Doc>),
}

impl Doc {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(s.into())
    }

    pub fn concat(parts: impl IntoIterator<Item = Doc>) -> Self {
        let mut items = Vec::new();
        for part in parts {
            match part {
                Self::Empty => {}
                Self::Concat(nested) => items.extend(nested),
                other => items.push(other),
            }
        }
        match items.len() {
            0 => Self::Empty,
            1 => items.pop().unwrap(),
            _ => Self::Concat(items),
        }
    }

    pub fn group(inner: Doc) -> Self {
        Self::Group(Box::new(inner))
    }

    pub fn indent(inner: Doc) -> Self {
        Self::Indent(Box::new(inner))
    }

    pub fn line_suffix(doc: Doc, breaks: bool) -> Self {
        Self::LineSuffix {
            doc: Box::new(doc),
            breaks,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Flat,
    Break,
}

fn fits(mut remaining: isize, mut stack: Vec<(usize, Mode, &Doc)>) -> bool {
    while let Some((ind, mode, doc)) = stack.pop() {
        if remaining < 0 {
            return false;
        }
        match doc {
            Doc::Empty => {}
            Doc::Text(s) => {
                if let Some(pos) = s.find('\n') {
                    remaining -= s[..pos].chars().count() as isize;
                    return remaining >= 0;
                }
                remaining -= s.chars().count() as isize;
            }
            Doc::HardLine => return mode == Mode::Break,
            Doc::SoftLine => {
                if mode == Mode::Break {
                    return true;
                }
            }
            Doc::SoftLineOrSpace => {
                if mode == Mode::Break {
                    return true;
                }
                remaining -= 1;
            }
            Doc::Indent(inner) => stack.push((ind + INDENT, mode, inner)),
            Doc::Group(inner) => stack.push((ind, Mode::Flat, inner)),
            Doc::LineSuffix { breaks, .. } => {
                if *breaks && mode == Mode::Flat {
                    return false;
                }
            }
            Doc::Concat(items) => {
                for item in items.iter().rev() {
                    stack.push((ind, mode, item));
                }
            }
        }
    }
    remaining >= 0
}

pub fn render(root: &Doc, width: usize) -> String {
    let mut out = String::new();
    let mut col = 0usize;
    let mut pending_indent: Option<usize> = None;
    let mut line_suffixes: Vec<(usize, &Doc)> = Vec::new();
    let mut stack: Vec<(usize, Mode, &Doc)> = vec![(0, Mode::Break, root)];

    while let Some((ind, mode, doc)) = stack.pop() {
        match doc {
            Doc::Empty => {}
            Doc::Text(s) => {
                if s.is_empty() {
                    continue;
                }
                if let Some(indent_cols) = pending_indent.take() {
                    for _ in 0..indent_cols {
                        out.push(' ');
                    }
                    col = indent_cols;
                }
                out.push_str(s);
                if let Some(last_nl) = s.rfind('\n') {
                    col = s[last_nl + 1..].chars().count();
                } else {
                    col += s.chars().count();
                }
            }
            Doc::HardLine => {
                if !line_suffixes.is_empty() {
                    stack.push((ind, mode, doc));
                    for (s_ind, s_doc) in line_suffixes.drain(..).rev() {
                        stack.push((s_ind, Mode::Flat, s_doc));
                    }
                    continue;
                }
                trim_trailing_spaces(&mut out);
                out.push('\n');
                col = 0;
                pending_indent = Some(ind);
            }
            Doc::SoftLine => {
                if mode == Mode::Break {
                    if !line_suffixes.is_empty() {
                        stack.push((ind, mode, doc));
                        for (s_ind, s_doc) in line_suffixes.drain(..).rev() {
                            stack.push((s_ind, Mode::Flat, s_doc));
                        }
                        continue;
                    }
                    trim_trailing_spaces(&mut out);
                    out.push('\n');
                    col = 0;
                    pending_indent = Some(ind);
                }
            }
            Doc::SoftLineOrSpace => {
                if mode == Mode::Break {
                    if !line_suffixes.is_empty() {
                        stack.push((ind, mode, doc));
                        for (s_ind, s_doc) in line_suffixes.drain(..).rev() {
                            stack.push((s_ind, Mode::Flat, s_doc));
                        }
                        continue;
                    }
                    trim_trailing_spaces(&mut out);
                    out.push('\n');
                    col = 0;
                    pending_indent = Some(ind);
                } else {
                    if let Some(indent_cols) = pending_indent.take() {
                        for _ in 0..indent_cols {
                            out.push(' ');
                        }
                        col = indent_cols;
                    }
                    out.push(' ');
                    col += 1;
                }
            }
            Doc::Indent(inner) => stack.push((ind + INDENT, mode, inner)),
            Doc::Group(inner) => {
                let mut probe = Vec::with_capacity(stack.len() + 1);
                probe.extend_from_slice(&stack);
                probe.push((ind, Mode::Flat, inner));
                let cur_col = pending_indent.unwrap_or(col);
                let remaining = width as isize - cur_col as isize;
                let group_mode = if fits(remaining, probe) {
                    Mode::Flat
                } else {
                    Mode::Break
                };
                stack.push((ind, group_mode, inner));
            }
            Doc::LineSuffix { doc: inner, .. } => {
                line_suffixes.push((ind, inner));
            }
            Doc::Concat(items) => {
                for item in items.iter().rev() {
                    stack.push((ind, mode, item));
                }
            }
        }
        if stack.is_empty() && !line_suffixes.is_empty() {
            for (s_ind, s_doc) in line_suffixes.drain(..).rev() {
                stack.push((s_ind, Mode::Flat, s_doc));
            }
        }
    }

    trim_trailing_spaces(&mut out);
    out
}

fn trim_trailing_spaces(out: &mut String) {
    while out.ends_with(' ') || out.ends_with('\t') {
        out.pop();
    }
}
