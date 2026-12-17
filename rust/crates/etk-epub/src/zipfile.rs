//! Minimal `zipfile.ZipFile` equivalent: names in central-directory order, members read whole.
use std::fs::File;
use std::io::{BufReader, Read, Write};
use zip::ZipArchive;

pub struct Zip {
    ar: ZipArchive<BufReader<File>>,
}

impl Zip {
    pub fn open(path: &str) -> zip::result::ZipResult<Self> {
        Ok(Self {
            ar: ZipArchive::new(BufReader::new(File::open(path)?))?,
        })
    }

    /// Member names in the order of the central directory (`ZipFile.namelist()`).
    pub fn namelist(&self) -> Vec<String> {
        (0..self.ar.len())
            .filter_map(|i| {
                self.ar
                    .name_for_index(i)
                    .and_then(|r| r.ok())
                    .map(|s| s.to_string())
            })
            .collect()
    }

    /// A member's bytes; with duplicate names, the last entry wins (as in Python's zipfile).
    pub fn read(&mut self, name: &str) -> zip::result::ZipResult<Vec<u8>> {
        let i = (0..self.ar.len())
            .rev()
            .find(|&i| {
                self.ar
                    .name_for_index(i)
                    .and_then(|r| r.ok())
                    .is_some_and(|n| n == name)
            })
            .ok_or(zip::result::ZipError::FileNotFound)?;
        let mut f = self.ar.by_index(i)?;
        let mut v = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut v)?;
        Ok(v)
    }
}

/// `bytes.decode("utf-8", "ignore")`: invalid sequences are dropped, not replaced.
pub fn decode_ignore(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len());
    for chunk in b.utf8_chunks() {
        s.push_str(chunk.valid());
    }
    s
}

/// Write an EPUB as the Python version does: `mimetype` first and stored, every other member deflated, in order.
pub fn write_epub(dst: &str, files: &[(String, Vec<u8>)]) -> zip::result::ZipResult<()> {
    use zip::write::SimpleFileOptions;
    let mut w = zip::ZipWriter::new(File::create(dst)?);
    w.start_file(
        "mimetype",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )?;
    w.write_all(b"application/epub+zip")?;
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, b) in files {
        if n != "mimetype" {
            w.start_file(n.as_str(), opt)?;
            w.write_all(b)?;
        }
    }
    w.finish()?;
    Ok(())
}
