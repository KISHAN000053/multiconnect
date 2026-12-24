use std::collections::VecDeque;

use thiserror::Error;

/// Maximum supported delayed-viewer frame width (720p).
pub const MAX_WIDTH: u32 = 1280;
/// Maximum supported delayed-viewer frame height (720p).
pub const MAX_HEIGHT: u32 = 720;
/// Maximum supported delayed-viewer frame rate (30 fps).
pub const MAX_FPS: u32 = 30;
/// Maximum supported base delay window in milliseconds.
pub const MAX_DELAY_MS: u32 = 500;
/// Hard 64 MiB pixel buffer cap across all queued frames.
pub const MAX_PIXEL_BYTES: usize = 64 * 1024 * 1024;
/// Minimum user-adjustable picture offset in milliseconds.
pub const MIN_PICTURE_OFFSET_MS: i32 = -250;
/// Maximum user-adjustable picture offset in milliseconds.
pub const MAX_PICTURE_OFFSET_MS: i32 = 250;
/// Maximum frames retained at 720p30 for a 500 ms window (15 frames).
pub const MAX_FRAMES: usize = (MAX_FPS as usize * MAX_DELAY_MS as usize) / 1000;

/// Single RGBA8 video frame for the delayed viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    pub pts_ms: i64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl VideoFrame {
    /// Returns the expected RGBA8 byte length (`width * height * 4`).
    pub fn expected_len(&self) -> Option<usize> {
        (self.width as usize)
            .checked_mul(self.height as usize)?
            .checked_mul(4)
    }

    /// Returns the resident pixel byte count of this frame.
    pub fn pixel_bytes(&self) -> usize {
        self.rgba.len()
    }

    /// Returns `true` if every pixel's RGB channels are black (`<= 2` per channel),
    /// matching OS compositor / HDCP black-frame output for protected content.
    pub fn is_all_black(&self) -> bool {
        if self.rgba.len() < 4 {
            return true;
        }
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[0] <= 2 && px[1] <= 2 && px[2] <= 2)
    }
}

/// Result of pushing a frame into [`RollingFrameBuffer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    /// Frame was accepted and queued.
    Queued,
    /// Frame was `AllBlack` (protected/blanked content); delayed viewer was disabled cleanly
    /// and all buffered pixel memory was released immediately.
    DisabledAllBlack,
    /// Delayed viewer is already disabled and dropped the incoming frame immediately.
    IgnoredDisabled,
}

/// Errors returned by [`RollingFrameBuffer`] operations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DelayedViewerError {
    #[error("frame dimensions {width}x{height} exceed 720p limit ({MAX_WIDTH}x{MAX_HEIGHT}) or are zero")]
    UnsupportedDimensions { width: u32, height: u32 },
    #[error("frame byte length {actual} does not match {expected} for {width}x{height} RGBA8")]
    InvalidPixelBuffer {
        width: u32,
        height: u32,
        expected: usize,
        actual: usize,
    },
    #[error("base delay {delay_ms} ms exceeds maximum {MAX_DELAY_MS} ms")]
    DelayOutOfRange { delay_ms: u32 },
    #[error("picture offset {offset_ms} ms outside allowed [{MIN_PICTURE_OFFSET_MS}, {MAX_PICTURE_OFFSET_MS}] ms")]
    OffsetOutOfRange { offset_ms: i32 },
}

/// Bounded delayed-viewer frame queue (max 720p30, max 500 ms, hard 64 MiB pixel cap)
/// with prompt release, `AllBlack` protected-content auto-disable, and ±250 ms picture offset.
#[derive(Debug)]
pub struct RollingFrameBuffer {
    frames: VecDeque<VideoFrame>,
    total_pixel_bytes: usize,
    base_delay_ms: u32,
    picture_offset_ms: i32,
    disabled_all_black: bool,
}

impl RollingFrameBuffer {
    /// Creates a new [`RollingFrameBuffer`] with `base_delay_ms` (clamped/validated up to 500 ms).
    pub fn new(base_delay_ms: u32) -> Result<Self, DelayedViewerError> {
        if base_delay_ms > MAX_DELAY_MS {
            return Err(DelayedViewerError::DelayOutOfRange {
                delay_ms: base_delay_ms,
            });
        }
        Ok(Self {
            frames: VecDeque::new(),
            total_pixel_bytes: 0,
            base_delay_ms,
            picture_offset_ms: 0,
            disabled_all_black: false,
        })
    }

    /// Returns `true` if the delayed viewer was cleanly disabled due to `AllBlack` detection.
    pub fn is_disabled(&self) -> bool {
        self.disabled_all_black
    }

    /// Returns total buffered pixel bytes across all queued frames (always `<= MAX_PIXEL_BYTES`).
    pub fn total_pixel_bytes(&self) -> usize {
        self.total_pixel_bytes
    }

    /// Returns the number of currently queued frames.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Returns `true` if no frames are queued.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Returns the current base delay in milliseconds.
    pub fn base_delay_ms(&self) -> u32 {
        self.base_delay_ms
    }

    /// Updates the base audio-sync delay (0..=500 ms).
    pub fn set_base_delay_ms(&mut self, delay_ms: u32) -> Result<(), DelayedViewerError> {
        if delay_ms > MAX_DELAY_MS {
            return Err(DelayedViewerError::DelayOutOfRange { delay_ms });
        }
        self.base_delay_ms = delay_ms;
        Ok(())
    }

    /// Returns the user-adjustable picture offset in milliseconds (`[-250, 250]`).
    pub fn picture_offset_ms(&self) -> i32 {
        self.picture_offset_ms
    }

    /// Sets the user-adjustable picture offset in milliseconds (`±250 ms`).
    pub fn set_picture_offset_ms(&mut self, offset_ms: i32) -> Result<(), DelayedViewerError> {
        if !(MIN_PICTURE_OFFSET_MS..=MAX_PICTURE_OFFSET_MS).contains(&offset_ms) {
            return Err(DelayedViewerError::OffsetOutOfRange { offset_ms });
        }
        self.picture_offset_ms = offset_ms;
        Ok(())
    }

    /// Computes the effective display delay (`base_delay_ms + picture_offset_ms`, floored at 0 ms).
    pub fn effective_delay_ms(&self) -> i64 {
        (self.base_delay_ms as i64 + self.picture_offset_ms as i64).max(0)
    }

    /// Immediately releases all queued frames and resets the `AllBlack` disabled flag.
    pub fn reset(&mut self) {
        self.clear_frames();
        self.disabled_all_black = false;
    }

    /// Immediately drops all queued frames and frees their pixel buffers.
    pub fn clear_frames(&mut self) {
        self.frames.clear();
        self.frames.shrink_to_fit();
        self.total_pixel_bytes = 0;
    }

    /// Pushes a frame into the rolling buffer.
    ///
    /// - Validates 720p max dimensions and RGBA8 buffer size.
    /// - Detects `AllBlack` frames and cleanly disables the delayed viewer, releasing all buffers.
    /// - Enforces the hard 64 MiB pixel cap and 720p30 500 ms frame cap by evicting oldest frames.
    pub fn push_frame(&mut self, frame: VideoFrame) -> Result<PushOutcome, DelayedViewerError> {
        if self.disabled_all_black {
            return Ok(PushOutcome::IgnoredDisabled);
        }

        if frame.width == 0
            || frame.height == 0
            || frame.width > MAX_WIDTH
            || frame.height > MAX_HEIGHT
        {
            return Err(DelayedViewerError::UnsupportedDimensions {
                width: frame.width,
                height: frame.height,
            });
        }

        let expected = frame
            .expected_len()
            .ok_or(DelayedViewerError::UnsupportedDimensions {
                width: frame.width,
                height: frame.height,
            })?;
        if frame.rgba.len() != expected {
            return Err(DelayedViewerError::InvalidPixelBuffer {
                width: frame.width,
                height: frame.height,
                expected,
                actual: frame.rgba.len(),
            });
        }

        if frame.is_all_black() {
            self.disabled_all_black = true;
            self.clear_frames();
            return Ok(PushOutcome::DisabledAllBlack);
        }

        let new_bytes = frame.pixel_bytes();
        while self.frames.len() >= MAX_FRAMES
            || self.total_pixel_bytes.saturating_add(new_bytes) > MAX_PIXEL_BYTES
        {
            let Some(evicted) = self.frames.pop_front() else {
                break;
            };
            self.total_pixel_bytes = self.total_pixel_bytes.saturating_sub(evicted.pixel_bytes());
        }

        self.total_pixel_bytes = self.total_pixel_bytes.saturating_add(new_bytes);
        self.frames.push_back(frame);
        Ok(PushOutcome::Queued)
    }

    /// Releases and returns the latest frame whose `pts_ms + effective_delay_ms <= now_ms`,
    /// promptly dropping any older superseded frames.
    pub fn pop_ready_frame(&mut self, now_ms: i64) -> Option<VideoFrame> {
        if self.disabled_all_black {
            return None;
        }
        let delay = self.effective_delay_ms();
        let mut latest_ready: Option<VideoFrame> = None;

        while let Some(front) = self.frames.front() {
            if front.pts_ms.saturating_add(delay) <= now_ms {
                if let Some(frame) = self.frames.pop_front() {
                    self.total_pixel_bytes =
                        self.total_pixel_bytes.saturating_sub(frame.pixel_bytes());
                    latest_ready = Some(frame);
                }
            } else {
                break;
            }
        }

        latest_ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_frame(pts_ms: i64, width: u32, height: u32, luma: u8) -> VideoFrame {
        let len = (width as usize) * (height as usize) * 4;
        let mut rgba = vec![luma; len];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        VideoFrame {
            pts_ms,
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn enforces_720p_and_64mib_cap_and_prompt_release() {
        let mut buf = RollingFrameBuffer::new(350).unwrap();

        // Reject > 720p
        let err = buf.push_frame(make_frame(0, 1920, 1080, 128)).unwrap_err();
        assert!(matches!(
            err,
            DelayedViewerError::UnsupportedDimensions { .. }
        ));

        // Push 20 frames at 720p; MAX_FRAMES (15) and 64 MiB cap keep memory bounded.
        for i in 0..20 {
            let outcome = buf.push_frame(make_frame(i * 33, 1280, 720, 100)).unwrap();
            assert_eq!(outcome, PushOutcome::Queued);
            assert!(buf.total_pixel_bytes() <= MAX_PIXEL_BYTES);
            assert!(buf.len() <= MAX_FRAMES);
        }

        // Before delay elapses, nothing is ready.
        assert!(buf.pop_ready_frame(300).is_none());

        // Once delay elapses, latest ready frame is returned and superseded frames are released.
        let frame = buf.pop_ready_frame(600).unwrap();
        assert!(frame.pts_ms + 350 <= 600);
        assert!(buf.total_pixel_bytes() < 15 * 1280 * 720 * 4);
    }

    #[test]
    fn all_black_disables_viewer_cleanly_and_frees_memory() {
        let mut buf = RollingFrameBuffer::new(350).unwrap();
        assert_eq!(
            buf.push_frame(make_frame(0, 640, 360, 80)).unwrap(),
            PushOutcome::Queued
        );
        assert!(buf.total_pixel_bytes() > 0);

        let outcome = buf.push_frame(make_frame(33, 640, 360, 0)).unwrap();
        assert_eq!(outcome, PushOutcome::DisabledAllBlack);
        assert!(buf.is_disabled());
        assert_eq!(buf.total_pixel_bytes(), 0);
        assert!(buf.is_empty());
        assert!(buf.pop_ready_frame(1000).is_none());

        // Subsequent frames are ignored while disabled.
        assert_eq!(
            buf.push_frame(make_frame(66, 640, 360, 90)).unwrap(),
            PushOutcome::IgnoredDisabled
        );
    }

    #[test]
    fn picture_offset_bounds_and_effective_delay() {
        let mut buf = RollingFrameBuffer::new(200).unwrap();
        assert_eq!(
            buf.set_picture_offset_ms(-251),
            Err(DelayedViewerError::OffsetOutOfRange { offset_ms: -251 })
        );
        assert_eq!(
            buf.set_picture_offset_ms(251),
            Err(DelayedViewerError::OffsetOutOfRange { offset_ms: 251 })
        );

        buf.set_picture_offset_ms(-150).unwrap();
        assert_eq!(buf.effective_delay_ms(), 50);

        buf.set_picture_offset_ms(-250).unwrap();
        assert_eq!(buf.effective_delay_ms(), 0);

        buf.set_picture_offset_ms(250).unwrap();
        assert_eq!(buf.effective_delay_ms(), 450);
    }
}
