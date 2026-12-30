//! A torrent's files as folders: what is ticked, what is open, and in which
//! order to download. Kept apart from the interface.

/// Priority levels, like a torrent client's menu. The last one skips the file.
pub const LEVELS: [(&str, Option<i8>); 10] = [
    ("Ultra High", Some(4)),
    ("Very High", Some(3)),
    ("High", Some(2)),
    ("Above Normal", Some(1)),
    ("Normal", Some(0)),
    ("Below Normal", Some(-1)),
    ("Low", Some(-2)),
    ("Very Low", Some(-3)),
    ("Ultra Low", Some(-4)),
    ("Off", None),
];

struct File {
    name: String,
    size: u64,
}

struct Folder {
    name: String,
    depth: usize,
    open: bool,
    folders: Vec<usize>,
    files: Vec<usize>,
    /// Every file below, however deep.
    all: Vec<usize>,
}

/// One line of the list. A negative key is a folder, else the file's number.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub key: i32,
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
    /// 0 none, 1 all, 2 some.
    pub check: u8,
    pub name: String,
    pub size: u64,
    pub priority: &'static str,
}

#[derive(Default)]
pub struct Tree {
    files: Vec<File>,
    /// The first is the unnamed top.
    folders: Vec<Folder>,
    on: Vec<bool>,
    prio: Vec<i8>,
}

impl Tree {
    pub fn new<'a>(files: impl IntoIterator<Item = (&'a str, u64)>) -> Tree {
        let folder = |name: &str, depth| Folder { name: name.into(), depth, open: depth == 0, folders: vec![], files: vec![], all: vec![] };
        let mut tree = Tree { folders: vec![folder("", 0)], ..Default::default() };
        for (i, (path, size)) in files.into_iter().enumerate() {
            let mut parts: Vec<&str> = path.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
            let name = parts.pop().unwrap_or(path);
            let mut at = 0;
            tree.folders[0].all.push(i);
            for (depth, part) in parts.into_iter().enumerate() {
                at = match tree.folders[at].folders.iter().copied().find(|f| tree.folders[*f].name == part) {
                    Some(found) => found,
                    None => {
                        tree.folders.push(folder(part, depth));
                        let new = tree.folders.len() - 1;
                        tree.folders[at].folders.push(new);
                        new
                    }
                };
                tree.folders[at].all.push(i);
            }
            tree.folders[at].files.push(i);
            tree.files.push(File { name: name.into(), size });
            tree.on.push(true);
            tree.prio.push(0);
        }
        tree
    }

    /// Ticks and priorities as a download has them: empty `files` is all of
    /// them, empty `prio` all equal. Folders stay as they were opened.
    pub fn choose(&mut self, files: &[usize], prio: &[i8]) {
        for i in 0..self.files.len() {
            self.on[i] = files.is_empty() || files.contains(&i);
            self.prio[i] = prio.get(i).copied().unwrap_or(0);
        }
    }

    pub fn is_on(&self, file: usize) -> bool {
        self.on.get(file).copied().unwrap_or(false)
    }

    /// The files a key stands for.
    pub fn under(&self, key: i32) -> Vec<usize> {
        if key >= 0 {
            return if (key as usize) < self.files.len() { vec![key as usize] } else { vec![] };
        }
        self.folders.get((-(key + 1)) as usize).map(|f| f.all.clone()).unwrap_or_default()
    }

    fn check(&self, files: &[usize]) -> u8 {
        match files.iter().filter(|i| self.on[**i]).count() {
            0 => 0,
            n if n == files.len() => 1,
            _ => 2,
        }
    }

    fn priority(&self, files: &[usize]) -> &'static str {
        let level = |i: usize| self.on[i].then_some(self.prio[i]);
        let Some(first) = files.first().map(|i| level(*i)) else { return "Normal" };
        if files.iter().any(|i| level(*i) != first) {
            return "Mixed";
        }
        LEVELS.iter().find(|l| l.1 == first).map_or("Normal", |l| l.0)
    }

    /// Ticks or unticks the whole list.
    pub fn toggle_all(&mut self) {
        let on = self.check_all() != 1;
        self.on.fill(on);
    }

    pub fn check_all(&self) -> u8 {
        self.folders.first().map_or(0, |f| self.check(&f.all))
    }

    pub fn toggle(&mut self, key: i32) {
        let files = self.under(key);
        let on = self.check(&files) != 1;
        for i in files {
            self.on[i] = on;
        }
    }

    pub fn open_or_close(&mut self, key: i32) {
        if key < 0
            && let Some(f) = self.folders.get_mut((-(key + 1)) as usize)
        {
            f.open = !f.open;
        }
    }

    pub fn set_priority(&mut self, key: i32, level: usize) {
        let Some((_, value)) = LEVELS.get(level) else { return };
        for i in self.under(key) {
            match value {
                None => self.on[i] = false,
                Some(v) => {
                    self.on[i] = true;
                    self.prio[i] = *v;
                }
            }
        }
    }

    /// The lines on screen: in each folder its folders first, then its files.
    pub fn lines(&self) -> Vec<Line> {
        let mut out = vec![];
        if !self.folders.is_empty() {
            self.walk(0, 0, &mut out);
        }
        out
    }

    fn walk(&self, at: usize, depth: usize, out: &mut Vec<Line>) {
        for &f in &self.folders[at].folders {
            let d = &self.folders[f];
            out.push(Line {
                key: -(f as i32) - 1,
                depth: d.depth,
                folder: true,
                open: d.open,
                check: self.check(&d.all),
                name: d.name.clone(),
                size: d.all.iter().map(|i| self.files[*i].size).sum(),
                priority: self.priority(&d.all),
            });
            if d.open {
                self.walk(f, d.depth + 1, out);
            }
        }
        for &i in &self.folders[at].files {
            out.push(Line {
                key: i as i32,
                depth,
                folder: false,
                open: false,
                check: self.on[i] as u8,
                name: self.files[i].name.clone(),
                size: self.files[i].size,
                priority: self.priority(&[i]),
            });
        }
    }

    pub fn chosen(&self) -> Vec<usize> {
        (0..self.files.len()).filter(|i| self.on[*i]).collect()
    }

    pub fn count(&self) -> usize {
        self.files.len()
    }

    pub fn chosen_size(&self) -> u64 {
        self.chosen().into_iter().map(|i| self.files[i].size).sum()
    }

    /// What the download is told: which files (empty means all of them) and,
    /// if any was moved up or down, every file's priority.
    pub fn request(&self) -> (Vec<usize>, Vec<i8>) {
        let chosen = self.chosen();
        let ordered = chosen.iter().any(|i| self.prio[*i] != 0);
        let files = if chosen.len() == self.files.len() && !ordered { vec![] } else { chosen };
        (files, if ordered { self.prio.clone() } else { vec![] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movies() -> Tree {
        Tree::new([("Big/a.mp4", 30), ("Big/subs/en.srt", 1), ("Sintel\\s.mkv", 20), ("README.txt", 2)])
    }

    fn names(t: &Tree) -> Vec<String> {
        t.lines().iter().map(|l| format!("{}{}", "-".repeat(l.depth), l.name)).collect()
    }

    #[test]
    fn folders_come_first_and_only_the_top_ones_are_open() {
        let mut t = movies();
        assert_eq!(names(&t), ["Big", "-subs", "-a.mp4", "Sintel", "-s.mkv", "README.txt"]);
        let subs = t.lines()[1].key;
        t.open_or_close(subs);
        assert_eq!(names(&t)[2], "--en.srt");
        assert_eq!(t.lines()[0].size, 31);
    }

    #[test]
    fn a_download_s_choice_is_shown_again() {
        let mut t = movies();
        let big = t.lines()[0].key;
        t.open_or_close(big);
        t.choose(&[0, 2], &[2, 0, 0, 0]);
        assert_eq!((t.is_on(0), t.is_on(1), t.is_on(99)), (true, false, false));
        assert_eq!(t.request(), (vec![0, 2], vec![2, 0, 0, 0]));
        assert_eq!(names(&t), ["Big", "Sintel", "-s.mkv", "README.txt"]);
        t.choose(&[], &[]);
        assert_eq!(t.request(), (vec![], vec![]));
    }

    #[test]
    fn ticks_and_priorities_reach_everything_below() {
        let mut t = movies();
        assert_eq!(t.request(), (vec![], vec![]));
        t.toggle(1);
        assert_eq!((t.lines()[0].check, t.lines()[0].priority, t.check_all()), (2, "Mixed", 2));
        assert_eq!((t.chosen(), t.chosen_size()), (vec![0, 2, 3], 52));
        let big = t.lines()[0].key;
        t.set_priority(big, 9);
        assert_eq!((t.lines()[0].check, t.lines()[0].priority), (0, "Off"));
        t.set_priority(big, 2);
        assert_eq!(t.request(), (vec![0, 1, 2, 3], vec![2, 2, 0, 0]));
        t.toggle_all();
        assert!(t.chosen().is_empty());
        t.toggle_all();
        assert_eq!(t.chosen().len(), 4);
        t.toggle(99);
        t.toggle(-99);
        t.set_priority(0, 99);
        assert!(Tree::default().lines().is_empty());
    }
}
