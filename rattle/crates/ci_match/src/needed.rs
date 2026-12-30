//! Куски слов, без которых шаблон не совпадёт: по ним файлы отбирают, не читая их.

use crate::syntax::{self, Flags, Kind, Tree};

/// Подряд идущие буквы и цифры: на каждом месте — одна из перечисленных.
pub type Piece = Vec<Vec<char>>;

/// Столько символов бывает на одном месте куска: буква в разных регистрах.
const CHOICES: u32 = 4;
/// Дальше кусок не растёт, и больше вариантов не нужно.
const LONGEST: usize = 64;
const VARIANTS: usize = 32;

struct Finder<'a> {
    tree: &'a Tree,
    current: Piece,
    /// Лучший набор: в совпадении есть хотя бы один из кусков.
    best: Vec<Piece>,
}

/// Длина самого короткого куска набора.
fn weight(pieces: &[Piece]) -> usize {
    let mut least = 0;
    for piece in pieces {
        if least == 0 || piece.len() < least {
            least = piece.len();
        }
    }
    least
}

impl Finder<'_> {
    fn offer(&mut self, pieces: Vec<Piece>) {
        if weight(&pieces) > weight(&self.best) {
            self.best = pieces;
        }
    }

    fn flush(&mut self) {
        if !self.current.is_empty() {
            let piece = std::mem::take(&mut self.current);
            self.offer(vec![piece]);
        }
    }

    fn add(&mut self, ranges: &[(u32, u32)]) {
        let mut chars = Vec::new();
        for (low, high) in ranges {
            if high - low >= CHOICES {
                return self.flush();
            }
            for code in *low..=*high {
                match char::from_u32(code) {
                    Some(c) if c.is_alphanumeric() => chars.push(c),
                    _ => return self.flush(),
                }
            }
        }
        if chars.is_empty() || chars.len() > CHOICES as usize {
            return self.flush();
        }
        if self.current.len() < LONGEST {
            self.current.push(chars);
        }
    }

    /// Все куски узла, кроме тех, что продолжают соседние.
    fn alone(&self, node: usize) -> Vec<Piece> {
        let mut inner = Finder {
            tree: self.tree,
            current: Vec::new(),
            best: Vec::new(),
        };
        inner.visit(node);
        inner.flush();
        inner.best
    }

    /// Глубина дерева ограничена разбором.
    fn visit(&mut self, node: usize) {
        match &self.tree.nodes[node].kind {
            Kind::Empty | Kind::Flags | Kind::Look { .. } => {}
            Kind::Set(ranges) => self.add(ranges),
            Kind::Group { sub, .. } => self.visit(*sub),
            Kind::Concat(items) => {
                for item in items {
                    self.visit(*item);
                }
            }
            Kind::Repeat { sub, min, .. } => {
                self.flush();
                if *min > 0 {
                    let pieces = self.alone(*sub);
                    self.offer(pieces);
                }
            }
            Kind::Alternate(items) => {
                self.flush();
                let mut all = Vec::new();
                for item in items {
                    let pieces = self.alone(*item);
                    if pieces.is_empty() || all.len() + pieces.len() > VARIANTS {
                        return;
                    }
                    all.extend(pieces);
                }
                self.offer(all);
            }
        }
    }
}

/// Любое совпадение содержит хотя бы один из этих кусков. Пусто — таких кусков нет.
/// Режимы те же, что у `Regex::with_options`.
pub fn needed(pattern: &str, multi_line: bool, ignore_case: bool) -> Vec<Piece> {
    let chars: Vec<char> = pattern.chars().collect();
    let tree = match syntax::parse(&chars, Flags::new(multi_line, ignore_case)) {
        Ok(tree) => tree,
        Err(_) => return Vec::new(),
    };
    let mut finder = Finder {
        tree: &tree,
        current: Vec::new(),
        best: Vec::new(),
    };
    finder.visit(tree.root);
    finder.flush();
    finder.best
}
