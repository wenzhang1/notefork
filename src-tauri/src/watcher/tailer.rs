use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::Result;
use crate::adapters::parse_complete_lines;

/// Tracks per-file byte offsets so JSONL logs can be tailed incrementally without
/// splitting multi-byte UTF-8 sequences or partial trailing JSON lines.
#[derive(Debug, Default)]
pub struct IncrementalTailer {
    offsets: HashMap<PathBuf, u64>,
}

impl IncrementalTailer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_new_complete_lines(&mut self, path: &Path) -> Result<Vec<Vec<u8>>> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();

        let mut offset = self.offsets.get(path).copied().unwrap_or(0);
        if file_len < offset {
            offset = 0;
        }

        if file_len == offset {
            self.offsets.insert(path.to_path_buf(), offset);
            return Ok(Vec::new());
        }

        file.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::with_capacity((file_len - offset) as usize);
        file.read_to_end(&mut buf)?;

        let (lines, consumed) = parse_complete_lines(&buf);
        self.offsets
            .insert(path.to_path_buf(), offset + consumed as u64);

        Ok(lines.into_iter().map(|line| line.to_vec()).collect())
    }
}

