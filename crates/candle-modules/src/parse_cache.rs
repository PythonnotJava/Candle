//! Cache clean, unbound syntax trees only. Name resolution, aliases, type
//! checking and generic specialization run on the current graph after edits.
//! File slots are reused so repeated edits do not leave a history of ASTs.

use candle_ast::CompilationUnit;
use candle_source::SourceFile;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

pub(crate) struct ParseCache {
    dir: PathBuf,
    compiler: String,
    hits: usize,
    reads: usize,
}

impl ParseCache {
    pub fn new(dir: &Path, compiler: &str) -> Option<Self> {
        let dir = dir.join("modules");
        fs::create_dir_all(&dir).ok()?;
        Some(Self {
            dir,
            compiler: compiler.into(),
            hits: 0,
            reads: 0,
        })
    }

    // Spans contain the file ID. A different traversal order must invalidate
    // affected slots even when the text of that dependency has not changed.
    fn key(&self, source: &SourceFile) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"Candle module v1\0");
        hash.update(&self.compiler);
        hash.update(source.id().0.to_le_bytes());
        hash.update(source.name());
        hash.update(b"\0");
        hash.update(source.text());
        hash.finalize().into()
    }

    fn path(&self, source: &SourceFile) -> PathBuf {
        self.dir.join(format!("{}.ast", source.id().0))
    }

    pub fn get(&mut self, source: &SourceFile) -> Option<CompilationUnit> {
        self.reads += 1;
        let path = self.path(source);
        // Do not load arbitrarily large or partially written artifacts.
        let size = path.metadata().ok()?.len();
        if !(64..=128 * 1024 * 1024).contains(&size) {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        let (key, rest) = bytes.split_at_checked(32)?;
        if key != self.key(source) {
            return None;
        }
        let (checksum, payload) = rest.split_at_checked(32)?;
        if checksum != &Sha256::digest(payload)[..] {
            return None;
        }
        let unit = postcard::from_bytes::<CompilationUnit>(payload).ok()?;
        if unit.span.file != source.id() {
            return None;
        }
        self.hits += 1;
        Some(unit)
    }

    pub fn store(&self, source: &SourceFile, unit: &CompilationUnit) {
        let Ok(payload) = postcard::to_allocvec(unit) else {
            return;
        };
        let path = self.path(source);
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let Ok(mut file) = fs::File::create_new(&tmp) else {
            return;
        };
        let written = file
            .write_all(&self.key(source))
            .and_then(|_| file.write_all(&Sha256::digest(&payload)))
            .and_then(|_| file.write_all(&payload));
        drop(file);
        if written.is_err() || fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(tmp);
        }
    }
}

impl Drop for ParseCache {
    fn drop(&mut self) {
        if env::var_os("CANDLE_TRACE_CACHE").is_some() {
            eprintln!("candle: module cache {}/{} reused", self.hits, self.reads);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_source::FileId;

    #[test]
    fn only_matching_clean_trees_round_trip() {
        let root = env::temp_dir().join(format!("candle-parse-test-{}", std::process::id()));
        let mut cache = ParseCache::new(&root, "compiler1").unwrap();
        let src = SourceFile::new(FileId(3), "dep.candle", "/// Doc\nint value() => 123;");
        let tokens = candle_lexer::lex(src.id(), src.text());
        let unit = candle_parser::parse(src.text(), &tokens.tokens)
            .unit
            .unwrap();
        cache.store(&src, &unit);
        assert_eq!(cache.get(&src).unwrap(), unit);
        assert!(
            cache
                .get(&SourceFile::new(
                    FileId(3),
                    "dep.candle",
                    "int value() => 321;"
                ))
                .is_none()
        );
        assert!(
            cache
                .get(&SourceFile::new(FileId(3), "other.candle", src.text()))
                .is_none()
        );
        assert!(
            ParseCache::new(&root, "compiler2")
                .unwrap()
                .get(&src)
                .is_none()
        );
        let mut bad = fs::read(cache.path(&src)).unwrap();
        *bad.last_mut().unwrap() ^= 1;
        fs::write(cache.path(&src), bad).unwrap();
        assert!(cache.get(&src).is_none());
        fs::remove_file(cache.path(&src)).unwrap();
        let _ = fs::remove_dir(&cache.dir);
        let _ = fs::remove_dir(root);
    }
}
