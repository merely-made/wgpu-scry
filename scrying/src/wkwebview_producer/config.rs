use std::path::PathBuf;

use dpi::PhysicalSize;

use crate::ColorPipeline;

#[derive(Clone, Debug)]
pub struct WkWebViewProducerConfig {
    pub size: PhysicalSize<u32>,
    pub offset: (f32, f32),
    pub data_dir: PathBuf,
    pub non_persistent: bool,
    pub navigation_timeout: std::time::Duration,
    pub frame_timeout: std::time::Duration,
    pub download_dir: PathBuf,
    pub color_pipeline: ColorPipeline,
    pub spellcheck_override: Option<bool>,
}

impl WkWebViewProducerConfig {
    pub fn new(size: PhysicalSize<u32>, data_dir: impl Into<PathBuf>) -> Self {
        let data_dir: PathBuf = data_dir.into();
        let download_dir = data_dir.join("downloads");
        Self {
            size,
            offset: (0.0, 0.0),
            data_dir,
            navigation_timeout: std::time::Duration::from_secs(5),
            frame_timeout: std::time::Duration::from_secs(2),
            download_dir,
            non_persistent: false,
            color_pipeline: ColorPipeline::Srgb,
            spellcheck_override: None,
        }
    }

    pub fn non_persistent(mut self) -> Self {
        self.non_persistent = true;
        self
    }

    pub fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset = (x, y);
        self
    }
}
