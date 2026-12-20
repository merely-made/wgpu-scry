use std::path::PathBuf;
use std::time::Duration;

use dpi::PhysicalSize;

#[derive(Clone, Debug)]
pub struct WebKitGtkProducerConfig {
    pub size: PhysicalSize<u32>,
    pub offset: (f32, f32),
    pub data_dir: PathBuf,
    pub navigation_timeout: Duration,
    pub frame_timeout: Duration,
}

impl WebKitGtkProducerConfig {
    pub fn new(size: PhysicalSize<u32>, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            size,
            offset: (0.0, 0.0),
            data_dir: data_dir.into(),
            navigation_timeout: Duration::from_secs(5),
            frame_timeout: Duration::from_secs(2),
        }
    }

    pub fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset = (x, y);
        self
    }
}
