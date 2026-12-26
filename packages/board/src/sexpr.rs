//! KiCad's file text: nested lists in round brackets of words and quoted strings.

#[derive(Clone, Debug)]
pub enum Item {
    Word(String),
    List(Vec<Item>),
}

impl Item {
    pub fn word(&self) -> Option<&str> {
        match self {
            Item::Word(word) => Some(word),
            Item::List(_) => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        self.word()?.parse().ok().filter(|n: &f64| n.is_finite())
    }

    pub fn items(&self) -> &[Item] {
        match self {
            Item::Word(_) => &[],
            Item::List(items) => items,
        }
    }

    /// The first word of a list, which says what it is.
    pub fn head(&self) -> &str {
        self.items().first().and_then(Item::word).unwrap_or("")
    }

    /// Each list inside this one that starts with `head`.
    pub fn all<'a>(&'a self, head: &'a str) -> impl Iterator<Item = &'a Item> {
        self.items().iter().filter(move |item| item.head() == head)
    }

    pub fn get(&self, head: &str) -> Option<&Item> {
        self.items().iter().find(|item| item.head() == head)
    }

    /// The `k`th value after the head, as a word.
    pub fn text(&self, k: usize) -> Option<&str> {
        self.items().get(k + 1)?.word()
    }

    /// The numbers after the head.
    pub fn numbers(&self) -> Vec<f64> {
        self.items()
            .iter()
            .skip(1)
            .filter_map(Item::number)
            .collect()
    }
}

/// The one list `text` holds.
pub fn parse(text: &str) -> Result<Item, String> {
    /// Deeper than any board file, and shallow enough to walk.
    const DEEPEST: usize = 200;
    let mut open: Vec<Vec<Item>> = vec![Vec::new()];
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '(' if open.len() > DEEPEST => return Err("the file is nested too deep".into()),
            '(' => open.push(Vec::new()),
            ')' => {
                let done = open.pop().expect("the outer list stays open");
                let Some(above) = open.last_mut() else {
                    return Err("the file closes a bracket it never opened".into());
                };
                above.push(Item::List(done));
            }
            '"' => {
                let mut word = String::new();
                loop {
                    match chars.next() {
                        Some((_, '"')) => break,
                        Some((_, '\\')) => word.extend(chars.next().map(|(_, c)| c)),
                        Some((_, c)) => word.push(c),
                        None => return Err("the file ends inside a string".into()),
                    }
                }
                open.last_mut().expect("a list").push(Item::Word(word));
            }
            c if c.is_whitespace() => {}
            _ => {
                let ends = |c: char| c.is_whitespace() || matches!(c, '(' | ')' | '"');
                while chars.next_if(|&(_, c)| !ends(c)).is_some() {}
                let end = chars.peek().map_or(text.len(), |&(end, _)| end);
                open.last_mut()
                    .expect("a list")
                    .push(Item::Word(text[at..end].into()));
            }
        }
    }
    match open.pop() {
        Some(mut top) if open.is_empty() && top.len() == 1 => Ok(top.remove(0)),
        _ => Err("the file is cut off".into()),
    }
}
