//! Upload progress of one publication.
use sirius_asset_core::Error;
use tokio::sync::watch;

#[derive(Clone, Default)]
pub struct UploadProgress {
    pub phase: String,
    pub completed: u64,
    pub total: u64,
    pub bytes: u64,
}

/// The progress so far and the channel that receives every change.
pub(super) struct Reporter {
    progress: UploadProgress,
    channel: Option<watch::Sender<UploadProgress>>,
}
impl Reporter {
    pub(super) fn new(total: u64, channel: Option<watch::Sender<UploadProgress>>) -> Self {
        let progress = UploadProgress {
            total,
            ..UploadProgress::default()
        };
        Self { progress, channel }
    }
    pub(super) fn phase(&mut self, phase: impl Into<String>) {
        self.progress.phase = phase.into();
        self.emit();
    }
    /// Count objects that are verified at their destination and the bytes sent for them.
    pub(super) fn advance(&mut self, objects: u64, bytes: u64) -> Result<(), Error> {
        let progress = &mut self.progress;
        progress.completed = progress.completed.checked_add(objects).ok_or(Error::Size)?;
        progress.bytes = progress.bytes.checked_add(bytes).ok_or(Error::Size)?;
        self.emit();
        Ok(())
    }
    fn emit(&self) {
        if let Some(channel) = &self.channel {
            channel.send_replace(self.progress.clone());
        }
    }
}
