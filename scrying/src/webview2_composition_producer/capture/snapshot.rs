use super::*;

impl WebView2CompositionProducer {
    pub fn request_snapshot_png(&mut self) -> Result<(), WebSurfaceError> {
        if self.pending_snapshot.is_some() {
            return Ok(());
        }
        let stream: IStream = unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) }
            .map_err(platform("CreateStreamOnHGlobal"))?;
        let (tx, rx) = mpsc::channel::<windows::core::Result<()>>();
        let handler =
            webview2_com::CapturePreviewCompletedHandler::create(Box::new(move |result| {
                let _ = tx.send(result);
                Ok(())
            }));
        unsafe {
            self.webview.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &handler,
            )
        }
        .map_err(platform("CapturePreview"))?;
        self.pending_snapshot = Some((stream, rx));
        Ok(())
    }

    pub fn poll_snapshot_png(&mut self) -> Result<Option<Vec<u8>>, WebSurfaceError> {
        let Some((_, receiver)) = self.pending_snapshot.as_ref() else {
            return Ok(None);
        };
        match receiver.try_recv() {
            Ok(result) => {
                if let Err(error) = result {
                    self.pending_snapshot = None;
                    return Err(platform("CapturePreview completion")(error));
                }
            },
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_snapshot = None;
                return Err(WebSurfaceError::Platform(
                    "CapturePreview completion channel closed unexpectedly".into(),
                ));
            },
        }
        let (stream, _) = self.pending_snapshot.take().expect("snapshot exists");
        let bytes = read_snapshot_stream(&stream)?;
        Ok(Some(bytes))
    }
}
