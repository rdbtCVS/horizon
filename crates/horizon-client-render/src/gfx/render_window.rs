//! Window operations used by the renderer. The host owns event dispatch and DPI changes.
use std::sync::Arc;
use wgpu::rwh::{DisplayHandle, HandleError, HasDisplayHandle};
use winit::{dpi::PhysicalSize, window::Window};

#[derive(Clone, Debug)]
pub enum RenderWindow {
    Desktop(Arc<Window>),
    #[cfg(target_vendor = "uwp")]
    CoreWindow {
        window: windows::UI::Core::CoreWindow,
        size: PhysicalSize<u32>,
    },
}

impl From<Arc<Window>> for RenderWindow {
    fn from(window: Arc<Window>) -> Self {
        Self::Desktop(window)
    }
}

impl RenderWindow {
    pub(super) fn desktop(&self) -> Option<&Arc<Window>> {
        match self {
            Self::Desktop(window) => Some(window),
            #[cfg(target_vendor = "uwp")]
            Self::CoreWindow { .. } => None,
        }
    }

    pub(super) fn inner_size(&self) -> PhysicalSize<u32> {
        match self {
            Self::Desktop(window) => window.inner_size(),
            #[cfg(target_vendor = "uwp")]
            Self::CoreWindow { size, .. } => *size,
        }
    }

    pub(super) fn pre_present_notify(&self) {
        if let Some(window) = self.desktop() {
            window.pre_present_notify();
        }
    }

    pub(super) fn display(&self) -> RenderDisplay {
        RenderDisplay(self.desktop().cloned())
    }

    pub(super) fn create_surface(
        &self,
        instance: &wgpu::Instance,
    ) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError> {
        match self {
            Self::Desktop(window) => instance.create_surface(window.clone()),
            #[cfg(target_vendor = "uwp")]
            Self::CoreWindow { window, .. } => core_window_surface(instance, window),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct RenderDisplay(Option<Arc<Window>>);

impl HasDisplayHandle for RenderDisplay {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        match &self.0 {
            Some(window) => window.as_ref().display_handle(),
            #[cfg(target_vendor = "uwp")]
            None => Ok(DisplayHandle::windows()),
            #[cfg(not(target_vendor = "uwp"))]
            None => unreachable!("desktop rendering always has a window"),
        }
    }
}

#[cfg(target_vendor = "uwp")]
#[allow(unsafe_code)]
fn core_window_surface(
    instance: &wgpu::Instance,
    window: &windows::UI::Core::CoreWindow,
) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError> {
    use std::ptr::NonNull;
    use wgpu::rwh::WinRtWindowHandle;
    use windows::core::Interface;

    let pointer = NonNull::new(window.as_raw()).expect("CoreWindow has a COM interface");
    // SAFETY: `window` keeps the COM interface live during this call. UWP only enables
    // the DX12 instance, whose WinRT surface path takes its own COM reference before
    // returning. The Windows display handle has no borrowed data.
    unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(DisplayHandle::windows().as_raw()),
            raw_window_handle: WinRtWindowHandle::new(pointer).into(),
        })
    }
}
