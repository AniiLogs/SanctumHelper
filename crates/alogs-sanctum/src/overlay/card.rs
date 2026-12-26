//! A window whose picture lies on the graphics card (Windows' DirectComposition). Windows 10 keeps such a window out of
//! copies of the screen; the one aLogs' overlays are otherwise drawn in (`alogs_capture::layered::Layered`) it does not
//! (Windows 10 19045: `SetWindowDisplayAffinity` answers "not enough memory"). `pane.rs` changes over to it only where
//! that is needed. The mouse always goes through it. Made and used on one thread, which handles its messages.
//!
//! After Idyll Helper's window over the game's full map (its `card.rs`), with one picture instead of two.

use super::canvas::Part;

#[cfg(windows)]
pub use imp::Card;

#[cfg(windows)]
mod imp {
    use super::Part;
    use std::cell::{Cell, RefCell};
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HMODULE, HWND};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::DirectComposition::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, Interface, Result, w};

    type Rect = (i32, i32, i32, i32);

    pub struct Card {
        hwnd: HWND,
        dev: ID3D11Device,
        ctx: ID3D11DeviceContext,
        dx: IDXGIDevice1,
        factory: IDXGIFactory2,
        dc: IDCompositionDevice,
        _target: IDCompositionTarget,
        root: IDCompositionVisual,
        /// The picture, and its size.
        chain: RefCell<Option<(IDXGISwapChain1, (i32, i32))>>,
        /// Where the window is, while it is up.
        at: Cell<Option<Rect>>,
    }

    impl Card {
        pub fn new() -> Result<Card> {
            unsafe {
                let (mut dev, mut ctx) = (None, None);
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
                let (dev, ctx) = (dev.ok_or_else(Error::empty)?, ctx.ok_or_else(Error::empty)?);
                let dx: IDXGIDevice1 = dev.cast()?;
                let factory: IDXGIFactory2 = dx.GetAdapter()?.GetParent()?;
                let dc: IDCompositionDevice = DCompositionCreateDevice(&dx)?;
                let module: HINSTANCE = GetModuleHandleW(None)?.into();
                // The same kind of window as aLogs' own overlays (alogs-capture registers it as it makes the first of
                // them): the plug-in Pickup Feed knows by it that a window over the game is one of ours.
                let hwnd = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("aLogsOverlay"), w!("Sanctum Helper"), WS_POPUP,
                    -32000, -32000, 1, 1, None, None, Some(module), None)?;
                let made = (|| {
                    SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
                    let target = dc.CreateTargetForHwnd(hwnd, true)?;
                    let root = dc.CreateVisual()?;
                    target.SetRoot(&root)?;
                    dc.Commit()?;
                    Ok((target, root))
                })();
                match made {
                    Ok((target, root)) => Ok(Card { hwnd, dev, ctx, dx, factory, dc, _target: target, root, chain: RefCell::new(None), at: Cell::new(None) }),
                    Err(e) => {
                        let _ = DestroyWindow(hwnd);
                        Err(e)
                    }
                }
            }
        }

        pub fn hwnd(&self) -> usize {
            self.hwnd.0 as usize
        }

        /// Shows a premultiplied RGBA picture as the whole window at this place of the screen (x, y, w, h). `drawn`: the
        /// part of it outside which it is nothing. An error: the graphics card has let go of it (its driver was
        /// replaced, the card reset), and the window is of no more use.
        pub fn show(&self, rgba: &[u8], drawn: Option<Part>, at: Rect) -> Result<()> {
            let (w, h) = (at.2, at.3);
            if w <= 0 || h <= 0 || rgba.len() < w as usize * h as usize * 4 {
                return Ok(());
            }
            unsafe {
                let mut held = self.chain.borrow_mut();
                let new = held.as_ref().is_none_or(|c| c.1 != (w, h));
                if new {
                    let desc = DXGI_SWAP_CHAIN_DESC1 { Width: w as u32, Height: h as u32, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default() };
                    *held = Some((self.factory.CreateSwapChainForComposition(&self.dx, &desc, None)?, (w, h)));
                }
                let Some((chain, _)) = held.as_ref() else { return Ok(()) };
                let to: ID3D11Texture2D = chain.GetBuffer(0)?;
                let mut view = None;
                self.dev.CreateRenderTargetView(&to, None, Some(&mut view))?;
                if let Some(view) = &view {
                    self.ctx.ClearRenderTargetView(view, &[0.0; 4]);
                }
                if let Some((x0, y0, x1, y1)) = drawn.map(|d| (d.0, d.1, d.2.min(w as u32), d.3.min(h as u32))).filter(|d| d.0 < d.2 && d.1 < d.3) {
                    let area = D3D11_BOX { left: x0, top: y0, front: 0, right: x1, bottom: y1, back: 1 };
                    // SAFETY: the box lies within the picture, whose length was looked at above
                    self.ctx.UpdateSubresource(&to, 0, Some(&area), rgba[(y0 as usize * w as usize + x0 as usize) * 4..].as_ptr().cast(), w as u32 * 4, 0);
                }
                chain.Present(0, DXGI_PRESENT(0)).ok()?;
                if new {
                    self.root.SetContent(chain)?;
                    self.dc.Commit()?;
                }
                // (in front of the others once, as it is made: from then on it keeps its place among them)
                if self.at.get() != Some(at) {
                    SetWindowPos(self.hwnd, None, at.0, at.1, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW)?;
                    self.at.set(Some(at));
                }
                self.dev.GetDeviceRemovedReason()
            }
        }

        /// Not seen, its picture let go. (Hidden, not moved away: a see-through window over the game costs at every
        /// frame, whatever is in it.)
        pub fn park(&self) {
            if self.at.take().is_none() {
                return;
            }
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = self.root.SetContent(None).and_then(|()| self.dc.Commit());
                *self.chain.borrow_mut() = None;
                self.ctx.ClearState();
                self.ctx.Flush();
            }
        }

        /// Out of (or back in) copies of the screen. Whether it is out of them now, by what Windows says.
        pub fn hide_from_capture(&self, on: bool) -> bool {
            unsafe {
                let _ = SetWindowDisplayAffinity(self.hwnd, if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
                let mut now = 0u32;
                GetWindowDisplayAffinity(self.hwnd, &mut now).is_ok() && now == WDA_EXCLUDEFROMCAPTURE.0
            }
        }
    }

    impl Drop for Card {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

/// Without Windows there is none.
#[cfg(not(windows))]
pub struct Card;

#[cfg(not(windows))]
impl Card {
    pub fn new() -> Result<Card, String> {
        Err("only on Windows".into())
    }
    pub fn hwnd(&self) -> usize {
        0
    }
    pub fn show(&self, _: &[u8], _: Option<Part>, _: (i32, i32, i32, i32)) -> Result<(), String> {
        Ok(())
    }
    pub fn park(&self) {}
    pub fn hide_from_capture(&self, _: bool) -> bool {
        false
    }
}
