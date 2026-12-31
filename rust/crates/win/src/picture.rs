//! Pictures and what GDI+ does with them.

use std::hash::{DefaultHasher, Hasher};
use std::marker::PhantomData;
use std::sync::OnceLock;

use crate::{Point, Rect, Size};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HGLOBAL};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC,
    HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Graphics::GdiPlus as gp;
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{STATFLAG_NONAME, STATSTG};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HCURSOR, ICONINFO, IDC_ARROW, LoadCursorW,
};
use windows::core::{Error, GUID, Result};

const RGB24: i32 = 0x21808;
pub(crate) const RGB32: i32 = 0x22009;
const ARGB32: i32 = 0x26200A;
const PNG: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
const JPEG: GUID = GUID::from_u128(0x557cf401_1a04_11d3_9a73_0000f81ef32e);
const QUALITY: GUID = GUID::from_u128(0x1d5be4b5_fa4a_452d_9cdd_5db35105e7eb);

/// Better ones take longer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaling {
    Nearest,
    Bilinear,
    Bicubic,
}

/// An owned GDI+ bitmap. It can move between threads but is used by one at a time.
pub struct Picture {
    image: *mut gp::GpBitmap,
    size: Size,
}

// SAFETY: a GDI+ bitmap and a DIB section belong to the process, not to a thread. Picture is not Sync.
unsafe impl Send for Picture {}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: the bitmap is ours and is disposed once.
        unsafe { gp::GdipDisposeImage(self.image.cast()) };
    }
}

pub(crate) fn check(status: gp::Status) -> Result<()> {
    if status == gp::Ok { Ok(()) } else { Err(Error::new(E_FAIL, format!("GDI+ error {}", status.0))) }
}

fn startup() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        // Version 2, as .NET asks for: with version 1 the same high-quality scaling takes twice as long.
        #[repr(C)]
        struct Input {
            base: gp::GdiplusStartupInput,
            parameters: i32,
        }
        let input = Input { base: gp::GdiplusStartupInput { GdiplusVersion: 2, ..Default::default() }, parameters: 0 };
        let mut token = 0;
        // SAFETY: both pointers are to locals, and version 2 reads the longer structure. GDI+ stays up as long as
        // the process, so the token isn't kept.
        unsafe { gp::GdiplusStartup(&mut token, (&raw const input).cast(), std::ptr::null_mut()) };
    });
}

/// A GDI+ drawing surface, over a picture or a device context that outlives it.
pub(crate) struct Graphics<'a>(*mut gp::GpGraphics, PhantomData<&'a mut Picture>);

impl Drop for Graphics<'_> {
    fn drop(&mut self) {
        // SAFETY: made by `of` or `from_dc` and deleted once.
        unsafe { gp::GdipDeleteGraphics(self.0) };
    }
}

impl<'a> Graphics<'a> {
    pub(crate) fn of(picture: &'a mut Picture) -> Result<Self> {
        let mut graphics = std::ptr::null_mut();
        // SAFETY: the bitmap is alive.
        check(unsafe { gp::GdipGetImageGraphicsContext(picture.image.cast(), &mut graphics) })?;
        Ok(Graphics(graphics, PhantomData))
    }

    /// # Safety
    /// `dc` must be a device context that stays valid as long as the result.
    pub(crate) unsafe fn from_dc(dc: HDC) -> Result<Self> {
        startup();
        let mut graphics = std::ptr::null_mut();
        // SAFETY: the caller's promise.
        check(unsafe { gp::GdipCreateFromHDC(dc, &mut graphics) })?;
        Ok(Graphics(graphics, PhantomData))
    }

    /// Pixels drawn replace what is there instead of being mixed with it.
    pub(crate) fn copy_pixels(&self) {
        // SAFETY: the graphics is alive.
        unsafe { gp::GdipSetCompositingMode(self.0, gp::CompositingModeSourceCopy) };
    }

    pub(crate) fn smoothing(&self, interpolation: gp::InterpolationMode, offset: gp::PixelOffsetMode) {
        // SAFETY: the graphics is alive.
        unsafe {
            gp::GdipSetInterpolationMode(self.0, interpolation);
            gp::GdipSetPixelOffsetMode(self.0, offset);
        }
    }

    pub(crate) fn clear(&self, argb: u32) {
        // SAFETY: the graphics is alive.
        unsafe { gp::GdipGraphicsClear(self.0, argb) };
    }

    pub(crate) fn fill(&self, argb: u32, area: Rect) {
        let mut brush = std::ptr::null_mut();
        // SAFETY: the graphics is alive; the brush is used and deleted only when it was made.
        unsafe {
            if gp::GdipCreateSolidFill(argb, &mut brush) == gp::Ok {
                gp::GdipFillRectangleI(self.0, brush.cast(), area.x, area.y, area.width, area.height);
                gp::GdipDeleteBrush(brush.cast());
            }
        }
    }

    /// Draws the whole picture over `to`.
    pub(crate) fn draw(&self, picture: &Picture, to: Rect) -> Result<()> {
        let from = picture.size;
        // SAFETY: both objects are alive; no attributes and no callback.
        check(unsafe {
            gp::GdipDrawImageRectRectI(
                self.0,
                picture.image.cast(),
                to.x,
                to.y,
                to.width,
                to.height,
                0,
                0,
                from.width,
                from.height,
                gp::UnitPixel,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
            )
        })
    }

    /// Draws the part `from` (x, y, width, height) of the picture over `to`, mirroring at the picture's edges.
    pub(crate) fn draw_part(&self, picture: &Picture, to: Rect, from: [f32; 4]) -> Result<()> {
        let mut edges = std::ptr::null_mut();
        // SAFETY: all objects are alive; the attributes are deleted once, after the drawing.
        unsafe {
            check(gp::GdipCreateImageAttributes(&mut edges))?;
            gp::GdipSetImageAttributesWrapMode(edges, gp::WrapModeTileFlipXY, 0, false);
            let [x, y, width, height] = from;
            let drawn = gp::GdipDrawImageRectRect(
                self.0,
                picture.image.cast(),
                to.x as f32,
                to.y as f32,
                to.width as f32,
                to.height as f32,
                x,
                y,
                width,
                height,
                gp::UnitPixel,
                edges,
                0,
                std::ptr::null_mut(),
            );
            gp::GdipDisposeImageAttributes(edges);
            check(drawn)
        }
    }
}

impl Picture {
    /// A black GDI+ bitmap with memory of its own.
    pub(crate) fn blank(size: Size, format: i32) -> Result<Picture> {
        startup();
        let mut image = std::ptr::null_mut();
        // SAFETY: without scan0 GDI+ allocates the pixels, and refuses sizes it can't have.
        check(unsafe { gp::GdipCreateBitmapFromScan0(size.width, size.height, 0, format, None, &mut image) })?;
        Ok(Picture { image, size })
    }

    /// From rows of 4 bytes a pixel, blue first, top row first; the fourth byte means nothing.
    pub fn of_pixels(pixels: &[u8], size: Size) -> Result<Picture> {
        let mut picture = Picture::blank(size, RGB24)?;
        picture.lay(pixels, size, RGB32, Point::default())?;
        Ok(picture)
    }

    /// Draws such pixels over a part of it, where the fourth byte says how solid each is.
    pub fn draw_over(&mut self, pixels: &[u8], size: Size, at: Point) -> Result<()> {
        self.lay(pixels, size, ARGB32, at)
    }

    fn lay(&mut self, pixels: &[u8], size: Size, format: i32, at: Point) -> Result<()> {
        let Size { width, height } = size;
        if width <= 0 || height <= 0 || pixels.len() < width as usize * height as usize * 4 {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let mut image = std::ptr::null_mut();
        // SAFETY: the pixels are as many as the size says, are only read, and outlive the bitmap that lies on them.
        check(unsafe { gp::GdipCreateBitmapFromScan0(width, height, width * 4, format, Some(pixels.as_ptr()), &mut image) })?;
        let there = Picture { image, size };
        Graphics::of(self)?.draw(&there, Rect::new(at.x, at.y, width, height))
    }

    /// Its pixels as `of_pixels` takes them.
    pub fn pixels(&self) -> Option<Vec<u8>> {
        let all = self.lock()?;
        Some((0..self.size.height as usize).flat_map(|y| all.row(y, self.size.width as usize * 4)).copied().collect())
    }

    /// As large as needed to cover that size, with what sticks out cut off evenly.
    pub fn covering(&self, size: Size) -> Result<Picture> {
        let scale = (size.width as f32 / self.size.width as f32).max(size.height as f32 / self.size.height as f32);
        let (width, height) = (size.width as f32 / scale, size.height as f32 / scale);
        let mut result = Picture::blank(size, RGB24)?;
        let graphics = Graphics::of(&mut result)?;
        graphics.smoothing(gp::InterpolationModeHighQualityBicubic, gp::PixelOffsetModeHalf);
        let from = [(self.size.width as f32 - width) / 2.0, (self.size.height as f32 - height) / 2.0, width, height];
        graphics.draw_part(self, Rect::new(0, 0, size.width, size.height), from)?;
        drop(graphics);
        Ok(result)
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn scaled(&self, size: Size, scaling: Scaling) -> Result<Picture> {
        let mut result = Picture::blank(size, RGB24)?;
        let graphics = Graphics::of(&mut result)?;
        let interpolation = match scaling {
            Scaling::Nearest => gp::InterpolationModeNearestNeighbor,
            Scaling::Bilinear => gp::InterpolationModeHighQualityBilinear,
            Scaling::Bicubic => gp::InterpolationModeHighQualityBicubic,
        };
        graphics.smoothing(interpolation, gp::PixelOffsetModeHalf);
        let from = [0.0, 0.0, self.size.width as f32, self.size.height as f32];
        graphics.draw_part(self, Rect::new(0, 0, size.width, size.height), from)?;
        drop(graphics);
        Ok(result)
    }

    /// `quality` from 1 to 100.
    pub fn jpeg(&self, quality: u32) -> Result<Vec<u8>> {
        let mut quality = quality;
        let parameter = gp::EncoderParameter {
            Guid: QUALITY,
            NumberOfValues: 1,
            Type: gp::EncoderParameterValueTypeLong.0 as u32,
            Value: (&raw mut quality).cast(),
        };
        self.encode(&JPEG, Some(&gp::EncoderParameters { Count: 1, Parameter: [parameter] }))
    }

    pub fn png(&self) -> Result<Vec<u8>> {
        self.encode(&PNG, None)
    }

    fn encode(&self, encoder: &GUID, parameters: Option<&gp::EncoderParameters>) -> Result<Vec<u8>> {
        // SAFETY: the stream owns its memory. The parameters and what they point to live through the save, and the
        // bytes are copied while the memory is locked, no further than the stream's own length.
        unsafe {
            let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            let parameters = parameters.map_or(std::ptr::null(), std::ptr::from_ref);
            check(gp::GdipSaveImageToStream(self.image.cast(), &stream, encoder, parameters))?;
            let mut stat = STATSTG::default();
            stream.Stat(&mut stat, STATFLAG_NONAME)?;
            let memory = GetHGlobalFromStream(&stream)?;
            let bytes = GlobalLock(memory);
            if bytes.is_null() {
                return Err(Error::from_thread());
            }
            let copy = std::slice::from_raw_parts(bytes.cast::<u8>(), stat.cbSize as usize).to_vec();
            _ = GlobalUnlock(memory);
            Ok(copy)
        }
    }

    /// Reads an image file's bytes into a 32-bit picture of its own, as `new Bitmap(image)` does.
    pub fn decode(file: &[u8]) -> Result<Picture> {
        startup();
        // SAFETY: the stream is a copy of the bytes.
        let stream = unsafe { SHCreateMemStream(Some(file)) }.ok_or_else(|| Error::from_hresult(E_FAIL))?;
        let mut image = std::ptr::null_mut();
        // SAFETY: the pointer is to a local. GDI+ holds its own reference to the stream while it needs it.
        check(unsafe { gp::GdipCreateBitmapFromStream(&stream, &mut image) })?;
        let mut loaded = Picture { image, size: Size::default() };
        let (mut width, mut height) = (0, 0);
        // SAFETY: the bitmap is alive and the pointers are to locals.
        unsafe {
            check(gp::GdipGetImageWidth(loaded.image.cast(), &mut width))?;
            check(gp::GdipGetImageHeight(loaded.image.cast(), &mut height))?;
        }
        loaded.size = Size { width: width as i32, height: height as i32 };
        let mut copy = Picture::blank(loaded.size, ARGB32)?;
        Graphics::of(&mut copy)?.draw(&loaded, Rect::new(0, 0, loaded.size.width, loaded.size.height))?;
        Ok(copy)
    }

    /// The same for two pictures that look the same, and hardly ever for others.
    pub fn fingerprint(&self) -> Option<u64> {
        let pixels = self.lock()?;
        let mut hash = DefaultHasher::new();
        (0..self.size.height as usize).for_each(|y| hash.write(pixels.row(y, self.size.width as usize * 4)));
        Some(hash.finish())
    }

    /// The pixels as blue, green, red, alpha.
    fn lock(&self) -> Option<Locked<'_>> {
        let all = gp::Rect { X: 0, Y: 0, Width: self.size.width, Height: self.size.height };
        let mut data = gp::BitmapData::default();
        // SAFETY: the rectangle is the whole bitmap and the pointers are to locals.
        check(unsafe { gp::GdipBitmapLockBits(self.image, &all, gp::ImageLockModeRead.0 as u32, ARGB32, &mut data) }).ok()?;
        Some(Locked { picture: self, data })
    }
}

struct Locked<'a> {
    picture: &'a Picture,
    data: gp::BitmapData,
}

impl Locked<'_> {
    fn row(&self, y: usize, length: usize) -> &[u8] {
        assert!(y < self.picture.size.height as usize && length <= self.data.Stride.unsigned_abs() as usize);
        // SAFETY: the row and length are inside the locked bitmap, which stays locked while borrowed.
        unsafe { std::slice::from_raw_parts(self.data.Scan0.cast::<u8>().offset(y as isize * self.data.Stride as isize), length) }
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: locked once by `lock`.
        unsafe { gp::GdipBitmapUnlockBits(self.picture.image, &mut self.data) };
    }
}

/// Memory for pictures of a part of the screen, used again for each.
pub struct Grab {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *mut u8,
    size: Size,
}

// SAFETY: a memory DC and a DIB section belong to the process and are used by one thread at a time. Grab is not Sync.
unsafe impl Send for Grab {}

impl Drop for Grab {
    fn drop(&mut self) {
        // SAFETY: made by `new` and given back once, the bitmap after it left the DC.
        unsafe {
            SelectObject(self.dc, self.before);
            _ = DeleteObject(self.bitmap.into());
            _ = DeleteDC(self.dc);
        }
    }
}

/// How the pointer is drawn into a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// As it looks at the moment.
    Now,
    Arrow,
}

impl Grab {
    pub fn new(size: Size) -> Result<Grab> {
        if size.width <= 0 || size.height <= 0 {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        let head = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.width,
            // Negative: the top row first.
            biHeight: -size.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        let mut pixels = std::ptr::null_mut();
        // SAFETY: the description lives through the call. What was made is given back by `drop`, or here when half of it failed.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(Error::from_thread());
            }
            match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
                Ok(bitmap) => Ok(Grab { dc, bitmap, before: SelectObject(dc, bitmap.into()), pixels: pixels.cast(), size }),
                Err(error) => {
                    _ = DeleteDC(dc);
                    Err(error)
                }
            }
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Takes what the screen shows from this point on. False when there is no screen.
    pub fn take(&mut self, from: Point) -> bool {
        // SAFETY: both DCs are valid, and the one of the screen is given back.
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return false;
            }
            let taken = BitBlt(self.dc, 0, 0, self.size.width, self.size.height, Some(screen), from.x, from.y, SRCCOPY).is_ok();
            ReleaseDC(None, screen);
            taken
        }
    }

    /// `at` counts from the picture's corner.
    pub fn draw_pointer(&mut self, at: Point, look: Look) {
        // SAFETY: the structures have their sizes; the two bitmaps that GetIconInfo makes are given back.
        unsafe {
            let shape = match look {
                Look::Now => {
                    let mut now = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
                    if GetCursorInfo(&mut now).is_err() || now.flags.0 & CURSOR_SHOWING.0 == 0 {
                        return;
                    }
                    now.hCursor
                }
                Look::Arrow => LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            };
            let hot = hot_spot(shape);
            _ = DrawIconEx(self.dc, at.x - hot.x, at.y - hot.y, shape.into(), 0, 0, 0, None, DI_NORMAL);
        }
    }

    /// Rows of 4 bytes a pixel, blue first, top row first; the fourth byte means nothing.
    pub fn pixels(&self) -> &[u8] {
        // SAFETY: the DIB section has this many bytes for as long as it exists, and GDI has finished with them.
        unsafe {
            _ = GdiFlush();
            std::slice::from_raw_parts(self.pixels, self.size.width as usize * self.size.height as usize * 4)
        }
    }

    pub fn picture(&self) -> Result<Picture> {
        Picture::of_pixels(self.pixels(), self.size)
    }
}

fn hot_spot(shape: HCURSOR) -> Point {
    let mut info = ICONINFO::default();
    // SAFETY: a place for the answer; the bitmaps in it are ours to delete.
    unsafe {
        if GetIconInfo(shape.into(), &mut info).is_err() {
            return Point::default();
        }
        for bitmap in [info.hbmMask, info.hbmColor].into_iter().filter(|b| !b.is_invalid()) {
            _ = DeleteObject(bitmap.into());
        }
    }
    Point { x: info.xHotspot as i32, y: info.yHotspot as i32 }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn plain(width: i32, height: i32, argb: u32) -> Picture {
        let mut picture = Picture::blank(Size { width, height }, RGB24).unwrap();
        Graphics::of(&mut picture).unwrap().fill(argb, Rect::new(0, 0, width, height));
        picture
    }

    pub(crate) fn pixel(picture: &Picture, x: i32, y: i32) -> u32 {
        let mut argb = 0;
        // SAFETY: the bitmap is alive; a point outside it is refused.
        check(unsafe { gp::GdipBitmapGetPixel(picture.image, x, y, &mut argb) }).unwrap();
        argb
    }

    #[test]
    fn png_and_jpeg_decode_again() {
        let picture = plain(37, 21, 0xff10_a040);
        let png = picture.png().unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(picture.scaled(Size { width: 20, height: 10 }, Scaling::Bicubic).unwrap().png().unwrap()[24..26], [8, 2]);
        let jpeg = picture.jpeg(60).unwrap();
        assert!(jpeg.starts_with(&[0xff, 0xd8, 0xff]) && jpeg.ends_with(&[0xff, 0xd9]));
        for bytes in [&png, &jpeg] {
            assert_eq!(Picture::decode(bytes).unwrap().size(), picture.size());
        }
        assert_eq!(pixel(&Picture::decode(&png).unwrap(), 36, 20), 0xff10_a040);
        assert!(Picture::decode(b"not a picture").is_err());
    }

    #[test]
    fn quality_changes_the_jpeg() {
        let mut picture = plain(64, 64, 0xff00_0000);
        let graphics = Graphics::of(&mut picture).unwrap();
        for i in 0..32 {
            graphics.fill(0xff00_0000 | (i * 0x07_0503), Rect::new(i as i32 * 2, 0, 1, 64 - i as i32));
        }
        drop(graphics);
        assert!(picture.jpeg(95).unwrap().len() > picture.jpeg(20).unwrap().len());
    }

    #[test]
    fn scaling_keeps_the_colour() {
        let picture = plain(40, 20, 0xff33_6699);
        for scaling in [Scaling::Nearest, Scaling::Bilinear, Scaling::Bicubic] {
            for size in [Size { width: 40, height: 20 }, Size { width: 90, height: 45 }, Size { width: 17, height: 9 }] {
                let scaled = picture.scaled(size, scaling).unwrap();
                assert_eq!(scaled.size(), size);
                assert_eq!(pixel(&scaled, size.width / 2, size.height / 2), 0xff33_6699, "{scaling:?} {size:?}");
            }
        }
        assert!(picture.scaled(Size { width: 0, height: 5 }, Scaling::Nearest).is_err());
    }

    #[test]
    fn a_pointer_is_drawn_where_it_points() {
        let mut grab = Grab::new(Size { width: 100, height: 60 }).unwrap();
        assert!(grab.pixels().iter().all(|&byte| byte == 0));
        grab.draw_pointer(Point { x: 40, y: 20 }, Look::Arrow);
        let marked = |x: i32, y: i32| grab.pixels()[(y * 100 + x) as usize * 4..][..3] != [0; 3];
        assert!((40..60).any(|x| (20..45).any(|y| marked(x, y))));
        assert!((0..30).all(|x| (0..60).all(|y| !marked(x, y))));
        assert_eq!(grab.picture().unwrap().size(), grab.size());
        assert!(Grab::new(Size { width: 0, height: 5 }).is_err());
    }
}
