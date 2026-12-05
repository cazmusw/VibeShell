use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::Path,
};

const MAX_AXIS: u32 = 128;
const MAX_LAYOUT_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Cell {
    pub column: u32,
    pub row: u32,
}

impl Cell {
    pub const fn new(column: u32, row: u32) -> Self {
        Self { column, row }
    }

    pub fn from_index(index: u32, columns: u32) -> Self {
        Self::new(index % columns, index / columns)
    }

    pub fn index(self, columns: u32) -> u32 {
        self.row * columns + self.column
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
}

impl Grid {
    pub fn new(columns: u32, rows: u32) -> Self {
        Self {
            columns: columns.clamp(1, MAX_AXIS),
            rows: rows.clamp(1, MAX_AXIS),
        }
    }

    fn contains(self, cell: Cell) -> bool {
        cell.column < self.columns && cell.row < self.rows
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Layout {
    cells: BTreeMap<String, Cell>,
}

impl Layout {
    pub fn load(path: &Path) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut contents = String::new();
        file.take(MAX_LAYOUT_BYTES + 1)
            .read_to_string(&mut contents)?;
        if contents.len() as u64 > MAX_LAYOUT_BYTES {
            return Err(io::Error::other(
                "Desktop layout file exceeds the size limit",
            ));
        }
        toml::from_str(&contents).map_err(io::Error::other)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let contents = toml::to_string(self).map_err(io::Error::other)?;
        if contents.len() as u64 > MAX_LAYOUT_BYTES {
            return Err(io::Error::other(
                "Desktop layout file exceeds the size limit",
            ));
        }
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing layout directory"))?;
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(contents.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    pub fn project<'a>(&self, keys: &[&'a str], grid: Grid) -> BTreeMap<&'a str, Cell> {
        let mut occupied = HashSet::new();
        let mut projected = BTreeMap::new();
        for &key in keys {
            if let Some(&cell) = self.cells.get(key)
                && grid.contains(cell)
                && occupied.insert(cell)
            {
                projected.insert(key, cell);
            }
        }
        let mut index = 0;
        for &key in keys {
            projected.entry(key).or_insert_with(|| {
                loop {
                    let cell = Cell::from_index(index, grid.columns);
                    index += 1;
                    if occupied.insert(cell) {
                        break cell;
                    }
                }
            });
        }
        projected
    }

    pub fn relocate(
        &mut self,
        projected: &BTreeMap<&str, Cell>,
        keys: &[&str],
        anchor: &str,
        destination: Cell,
        grid: Grid,
    ) -> bool {
        let Some(&start) = projected.get(anchor) else {
            return false;
        };
        if !keys.contains(&anchor) || destination == start || !grid.contains(destination) {
            return false;
        }
        let offset_x = destination.column as i64 - start.column as i64;
        let offset_y = destination.row as i64 - start.row as i64;
        let moving: HashSet<_> = keys.iter().copied().collect();
        let occupied: HashSet<_> = projected
            .iter()
            .filter_map(|(key, &cell)| (!moving.contains(key)).then_some(cell))
            .collect();
        let Some(updates): Option<Vec<_>> = keys
            .iter()
            .map(|&key| {
                let from = projected.get(key)?;
                let to = Cell::new(
                    u32::try_from(from.column as i64 + offset_x).ok()?,
                    u32::try_from(from.row as i64 + offset_y).ok()?,
                );
                (grid.contains(to) && !occupied.contains(&to)).then_some((key, to))
            })
            .collect()
        else {
            return false;
        };
        for (&key, &cell) in projected {
            self.remember(key, cell, grid);
        }
        for (key, cell) in updates {
            self.cells.insert(key.to_owned(), cell);
        }
        true
    }

    pub(crate) fn remember(&mut self, key: &str, cell: Cell, grid: Grid) {
        if grid.contains(cell) {
            self.cells.entry(key.to_owned()).or_insert(cell);
        }
    }

    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        if let Some(cell) = self.cells.remove(old) {
            self.cells.insert(new.to_owned(), cell);
            true
        } else {
            false
        }
    }
}
