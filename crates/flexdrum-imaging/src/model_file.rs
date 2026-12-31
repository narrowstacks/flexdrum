//! The optional networks that the user downloads ([`crate::dust_ai`], [`crate::auto_rotate`]):
//! where a model's file is, the check that it is the expected one, and its run by the pure Rust
//! `tract`. A model is not part of Flexdrum: it is checked against the size and SHA-256 here before
//! it is stored, and again each time it is loaded.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use sha2::{Digest, Sha256};
use tract_onnx::prelude::*;

/// A network: its input (planes of RGB) to its output.
pub type Network = dyn Fn(&[f32]) -> Result<Vec<f32>, String> + Send + Sync;

/// Why there is no result.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the model is not downloaded")]
    NotInstalled,
    #[error("the file is not the expected model")]
    WrongFile,
    #[error("stopped")]
    Stopped,
    #[error("{0}")]
    Failed(String),
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A file of a fixed release, whose content the hash pins.
#[derive(Debug)]
pub struct ModelFile {
    /// Its name in the models folder.
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    /// The shape of the input.
    pub input: [usize; 4],
}

impl ModelFile {
    fn check(&self, data: &[u8]) -> Result<(), Error> {
        let right = data.len() as u64 == self.size && hex(&Sha256::digest(data)) == self.sha256;
        right.then_some(()).ok_or(Error::WrongFile)
    }

    /// The model, checked and ready to run.
    fn load(&self, path: &Path) -> Result<Arc<Network>, Error> {
        let data = std::fs::read(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Error::NotInstalled,
            _ => Error::Failed(e.to_string()),
        })?;
        self.check(&data)?;
        let shape = self.input;
        let failed = |e: TractError| Error::Failed(e.to_string());
        let model = tract_onnx::onnx()
            .model_for_read(&mut &data[..])
            .and_then(|m| m.with_input_fact(0, f32::fact(shape).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(failed)?;
        Ok(Arc::new(move |rgb: &[f32]| {
            let run = || -> TractResult<Vec<f32>> {
                let input = Tensor::from_shape(&shape, rgb)?;
                let out = model.run(tvec!(input.into()))?;
                let out = out[0].cast_to::<f32>()?.into_owned();
                Ok(out.to_plain_array_view::<f32>()?.iter().copied().collect())
            };
            run().map_err(|e| e.to_string())
        }))
    }
}

/// A model in the user's models folder, and the network to use in place of it (tests).
#[derive(Clone)]
pub struct Installed {
    model: &'static ModelFile,
    path: PathBuf,
    stand_in: Option<Arc<Network>>,
}

impl Installed {
    pub fn new(model: &'static ModelFile, models: &Path) -> Installed {
        Installed {
            model,
            path: models.join(model.file),
            stand_in: None,
        }
    }

    /// Runs `network` in place of the model, so the UI tests need no download: any file then
    /// counts as the model.
    pub fn use_network(&mut self, network: Arc<Network>) {
        self.stand_in = Some(network);
    }

    /// Whether the model is downloaded (a file of its size; [`Installed::network`] checks its
    /// content).
    pub fn is_there(&self) -> bool {
        std::fs::metadata(&self.path)
            .is_ok_and(|m| m.len() == self.model.size || self.stand_in.is_some())
    }

    /// Stores the downloaded model when it is the expected file.
    pub fn install(&self, data: &[u8]) -> Result<(), Error> {
        if self.stand_in.is_none() {
            self.model.check(data)?;
        }
        write(&self.path, data).map_err(|e| Error::Failed(e.to_string()))
    }

    pub fn uninstall(&self) -> io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// The network, ready to run.
    pub fn network(&self) -> Result<Arc<Network>, Error> {
        match &self.stand_in {
            Some(_) if !self.path.exists() => Err(Error::NotInstalled),
            Some(n) => Ok(n.clone()),
            None => self.model.load(&self.path),
        }
    }
}

/// Writes `data` beside `path`, then moves it there, so a stopped write leaves no half file.
pub(crate) fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("part{}", std::process::id()));
    let done = std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_expected_file_is_installed() {
        static MODEL: ModelFile = ModelFile {
            file: "m.onnx",
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            input: [1, 3, 1, 1],
        };
        let dir = std::env::temp_dir().join(format!("flexdrum-model-{}", std::process::id()));
        let m = Installed::new(&MODEL, &dir);
        assert_eq!(m.install(b"abcd"), Err(Error::WrongFile));
        assert_eq!(m.install(b"abd"), Err(Error::WrongFile));
        assert!(!m.is_there() && m.uninstall().is_ok());
        assert_eq!(m.network().err(), Some(Error::NotInstalled));
        m.install(b"abc").unwrap();
        assert!(m.is_there());
        m.uninstall().unwrap();
        assert!(!m.is_there());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
