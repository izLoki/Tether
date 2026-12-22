//! Tether patch: what is needed to rebuild the GPU state after the device is lost.

use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use epaint::{ImageData, ImageDelta, TextureId, textures::TexturesDelta};

use crate::RenderState;

/// CPU copy of every live texture. egui sends each image once, so a new device would
/// otherwise start without the font atlas or any picture.
#[derive(Default)]
pub(crate) struct TextureStore(HashMap<TextureId, ImageDelta>);

impl TextureStore {
    /// Records a frame's changes. Applying the same delta twice is harmless.
    pub fn apply(&mut self, delta: &TexturesDelta) {
        #[expect(clippy::iter_over_hash_type)] // Textures are independent of each other
        for (id, deltas) in &delta.set {
            for image_delta in deltas {
                match image_delta.pos {
                    None => {
                        self.0.insert(*id, image_delta.clone());
                    }
                    Some(pos) => {
                        if let Some(full) = self.0.get_mut(id) {
                            patch(full, pos, image_delta);
                        }
                    }
                }
            }
        }
        #[expect(clippy::iter_over_hash_type)]
        for id in &delta.free {
            self.0.remove(id);
        }
    }

    pub fn upload(&self, render_state: &RenderState) {
        let mut renderer = render_state.renderer.write();
        #[expect(clippy::iter_over_hash_type)]
        for (id, image_delta) in &self.0 {
            renderer.update_texture(&render_state.device, &render_state.queue, *id, image_delta);
        }
    }
}

/// Copies a partial update into the stored full image.
fn patch(full: &mut ImageDelta, [x, y]: [usize; 2], part: &ImageDelta) {
    full.options = part.options;
    let ImageData::Color(target) = &mut full.image;
    let ImageData::Color(source) = &part.image;
    let [width, height] = source.size;
    let [full_width, full_height] = target.size;
    if x + width > full_width || y + height > full_height {
        return;
    }
    let target = Arc::make_mut(target);
    for row in 0..height {
        let to = (y + row) * full_width + x;
        target.pixels[to..to + width]
            .copy_from_slice(&source.pixels[row * width..(row + 1) * width]);
    }
}

/// A flag raised when `device` is lost. Each device gets its own.
pub(crate) fn watch(device: &wgpu::Device) -> Arc<AtomicBool> {
    let lost = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&lost);
    device.set_device_lost_callback(move |reason, message| {
        log::error!("GPU device lost ({reason:?}): {message}");
        flag.store(true, Ordering::SeqCst);
    });
    lost
}

#[cfg(test)]
mod tests {
    use super::*;
    use epaint::{Color32, ColorImage, textures::TextureOptions};

    const ID: TextureId = TextureId::Managed(7);

    fn delta(pos: Option<[usize; 2]>, size: [usize; 2], color: Color32) -> TexturesDelta {
        let mut out = TexturesDelta::default();
        let image = ColorImage::filled(size, color);
        let options = TextureOptions::LINEAR;
        out.set.entry(ID).or_default().push(ImageDelta {
            image: image.into(),
            options,
            pos,
        });
        out
    }

    /// Applies a delta the way the painter does; epaint asserts it is emptied before drop.
    fn apply(store: &mut TextureStore, mut delta: TexturesDelta) {
        store.apply(&delta);
        delta.clear();
    }

    fn pixels(store: &TextureStore) -> Vec<Color32> {
        let ImageData::Color(image) = &store.0[&ID].image;
        image.pixels.clone()
    }

    #[test]
    fn partial_updates_are_merged_into_the_full_image() {
        let mut store = TextureStore::default();
        apply(&mut store, delta(None, [3, 2], Color32::BLACK));
        apply(&mut store, delta(Some([1, 1]), [2, 1], Color32::WHITE));
        let (b, w) = (Color32::BLACK, Color32::WHITE);
        assert_eq!(pixels(&store), vec![b, b, b, b, w, w]);
    }

    #[test]
    fn an_update_that_does_not_fit_is_ignored() {
        let mut store = TextureStore::default();
        apply(&mut store, delta(None, [2, 2], Color32::BLACK));
        apply(&mut store, delta(Some([1, 0]), [2, 1], Color32::WHITE));
        assert_eq!(pixels(&store), vec![Color32::BLACK; 4]);
    }

    #[test]
    fn freed_textures_are_forgotten() {
        let mut store = TextureStore::default();
        apply(&mut store, delta(None, [1, 1], Color32::BLACK));
        let mut free = TexturesDelta::default();
        free.free.insert(ID);
        apply(&mut store, free);
        assert!(store.0.is_empty());
    }
}
