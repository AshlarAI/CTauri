// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Native system clipboard access for reading and writing text and RGBA images.

pub mod plugin;

use std::borrow::Cow;

use crate::{AppHandle, Manager, Runtime, image::Image};

/// Extension trait providing access to [`Clipboard`] on [`AppHandle`], [`Window`](crate::Window), and other [`Manager`] types.
pub trait ClipboardExt<R: Runtime> {
  /// Returns the clipboard manager handle for this application.
  fn clipboard(&self) -> Clipboard<R>;
}

impl<R: Runtime, T: Manager<R>> ClipboardExt<R> for T {
  fn clipboard(&self) -> Clipboard<R> {
    Clipboard {
      app_handle: self.app_handle().clone(),
    }
  }
}

/// Handle for reading and writing text and image data on the system clipboard.
#[derive(Debug, Clone)]
pub struct Clipboard<R: Runtime> {
  #[allow(dead_code)]
  app_handle: AppHandle<R>,
}

impl<R: Runtime> Clipboard<R> {
  /// Reads plain UTF-8 text from the system clipboard.
  pub fn read_text(&self) -> crate::Result<String> {
    let mut clipboard = open_clipboard()?;
    clipboard
      .get_text()
      .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to read clipboard text: {err}")))
  }

  /// Writes plain UTF-8 text to the system clipboard.
  pub fn write_text<'a>(&self, text: impl Into<Cow<'a, str>>) -> crate::Result<()> {
    let mut clipboard = open_clipboard()?;
    clipboard
      .set_text(text)
      .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to write clipboard text: {err}")))
  }

  /// Reads an RGBA [`Image`] from the system clipboard.
  pub fn read_image(&self) -> crate::Result<Image<'static>> {
    let mut clipboard = open_clipboard()?;
    let data = clipboard
      .get_image()
      .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to read clipboard image: {err}")))?;
    arboard_to_image(data)
  }

  /// Writes an RGBA [`Image`] to the system clipboard.
  pub fn write_image(&self, image: &Image<'_>) -> crate::Result<()> {
    let mut clipboard = open_clipboard()?;
    let data = image_to_arboard(image)?;
    clipboard
      .set_image(data)
      .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to write clipboard image: {err}")))
  }

  /// Clears the contents of the system clipboard.
  pub fn clear(&self) -> crate::Result<()> {
    let mut clipboard = open_clipboard()?;
    clipboard
      .clear()
      .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to clear clipboard: {err}")))
  }
}

fn open_clipboard() -> crate::Result<arboard::Clipboard> {
  arboard::Clipboard::new()
    .map_err(|err| crate::Error::Anyhow(anyhow::anyhow!("failed to access clipboard: {err}")))
}

/// Converts a Tauri RGBA [`Image`] into an [`arboard::ImageData`] slice, validating buffer length.
pub(crate) fn image_to_arboard<'a>(image: &'a Image<'_>) -> crate::Result<arboard::ImageData<'a>> {
  let width = usize::try_from(image.width()).map_err(|_| {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "image width overflows usize")
  })?;
  let height = usize::try_from(image.height()).map_err(|_| {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "image height overflows usize")
  })?;
  let expected = width
    .checked_mul(height)
    .and_then(|px| px.checked_mul(4))
    .ok_or_else(|| {
      std::io::Error::new(std::io::ErrorKind::InvalidInput, "image dimensions overflow")
    })?;

  let rgba = image.rgba();
  if rgba.len() != expected {
    return Err(crate::Error::InvalidIcon(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      format!(
        "RGBA buffer has {} bytes but a {}x{} image needs {expected}",
        rgba.len(),
        image.width(),
        image.height()
      ),
    )));
  }

  Ok(arboard::ImageData {
    width,
    height,
    bytes: Cow::Borrowed(rgba),
  })
}

/// Converts an [`arboard::ImageData`] buffer into an owned Tauri RGBA [`Image`], validating dimensions and length.
pub(crate) fn arboard_to_image(data: arboard::ImageData<'_>) -> crate::Result<Image<'static>> {
  let width = u32::try_from(data.width).map_err(|_| {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "image width overflows u32")
  })?;
  let height = u32::try_from(data.height).map_err(|_| {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "image height overflows u32")
  })?;
  let expected = (width as usize)
    .checked_mul(height as usize)
    .and_then(|px| px.checked_mul(4))
    .ok_or_else(|| {
      std::io::Error::new(std::io::ErrorKind::InvalidInput, "image dimensions overflow")
    })?;

  if data.bytes.len() != expected {
    return Err(crate::Error::InvalidIcon(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      format!(
        "RGBA buffer has {} bytes but a {width}x{height} image needs {expected}",
        data.bytes.len()
      ),
    )));
  }

  Ok(Image::new_owned(data.bytes.into_owned(), width, height))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn image_to_arboard_and_back_roundtrip() {
    let pixels = vec![
      255, 0, 0, 255, // red
      0, 255, 0, 255, // green
      0, 0, 255, 255, // blue
      255, 255, 255, 128, // semi-transparent white
    ];
    let tauri_img = Image::new(&pixels, 2, 2);

    let arboard_data = image_to_arboard(&tauri_img).expect("convert to arboard ImageData");
    assert_eq!(arboard_data.width, 2);
    assert_eq!(arboard_data.height, 2);
    assert_eq!(arboard_data.bytes.as_ref(), pixels.as_slice());

    let roundtrip = arboard_to_image(arboard_data).expect("convert back to Tauri Image");
    assert_eq!(roundtrip.width(), 2);
    assert_eq!(roundtrip.height(), 2);
    assert_eq!(roundtrip.rgba(), pixels.as_slice());
  }

  #[test]
  fn image_conversion_rejects_mismatched_buffer_length() {
    let bad_img = Image::new(&[1, 2, 3], 2, 2);
    let err = image_to_arboard(&bad_img).unwrap_err();
    assert!(matches!(err, crate::Error::InvalidIcon(_)));

    let bad_arboard = arboard::ImageData {
      width: 2,
      height: 2,
      bytes: Cow::Borrowed(&[0, 1, 2, 3]),
    };
    let err = arboard_to_image(bad_arboard).unwrap_err();
    assert!(matches!(err, crate::Error::InvalidIcon(_)));
  }
}
