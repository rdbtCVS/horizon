//! CoreApplication owns the view and runs the game on its dispatcher thread.
pub(crate) mod download;
pub(crate) mod input;
pub(crate) mod session;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    ApplicationModel::{
        Activation::IActivatedEventArgs,
        Core::{
            CoreApplication, CoreApplicationView, IFrameworkView, IFrameworkView_Impl,
            IFrameworkViewSource, IFrameworkViewSource_Impl,
        },
        SuspendingDeferral, SuspendingEventArgs,
    },
    Foundation::{EventHandler, TypedEventHandler},
    Graphics::Display::DisplayInformation,
    UI::Core::{CoreProcessEventsOption, CoreWindow, CoreWindowEventArgs},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HSTRING, IInspectable, Ref, Result, implement},
};
use winit::dpi::PhysicalSize;

#[derive(Default)]
struct Events {
    activated: AtomicBool,
    closed: AtomicBool,
    focused: AtomicBool,
    suspended: AtomicBool,
    deferral: Mutex<Option<SuspendingDeferral>>,
}

pub(crate) struct Host {
    pub window: CoreWindow,
    events: Arc<Events>,
}

impl Host {
    pub fn pump(&self, wait: bool) -> Result<()> {
        let mode = if wait {
            CoreProcessEventsOption::ProcessOneAndAllPending
        } else {
            CoreProcessEventsOption::ProcessAllIfPresent
        };
        self.window.Dispatcher()?.ProcessEvents(mode)
    }

    pub fn size(&self) -> Result<PhysicalSize<u32>> {
        let bounds = self.window.Bounds()?;
        let scale = DisplayInformation::GetForCurrentView()?.LogicalDpi()? / 96.0;
        Ok(PhysicalSize::new(
            (bounds.Width * scale).round() as u32,
            (bounds.Height * scale).round() as u32,
        ))
    }

    pub fn closed(&self) -> bool {
        self.events.closed.load(Ordering::Acquire)
    }

    pub fn focused(&self) -> bool {
        self.events.focused.load(Ordering::Acquire)
    }

    pub fn suspended(&self) -> bool {
        self.events.suspended.load(Ordering::Acquire)
    }

    pub fn suspend_deferral(&self) -> Option<SuspendingDeferral> {
        self.events
            .deferral
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}

pub(crate) fn host() -> Rc<Host> {
    HOST.with_borrow(|host| host.as_ref().expect("WinRT view has started").clone())
}

#[implement(IFrameworkViewSource)]
struct ViewSource {
    start: fn(),
}

impl IFrameworkViewSource_Impl for ViewSource_Impl {
    fn CreateView(&self) -> Result<IFrameworkView> {
        Ok(View {
            start: self.start,
            application: RefCell::new(None),
            window: RefCell::new(None),
            events: Arc::default(),
            activation: Cell::new(None),
            suspension: Cell::new(None),
            resumption: Cell::new(None),
            focus: Cell::new(None),
            close: Cell::new(None),
        }
        .into())
    }
}

#[implement(IFrameworkView)]
struct View {
    start: fn(),
    application: RefCell<Option<CoreApplicationView>>,
    window: RefCell<Option<CoreWindow>>,
    events: Arc<Events>,
    activation: Cell<Option<i64>>,
    suspension: Cell<Option<i64>>,
    resumption: Cell<Option<i64>>,
    focus: Cell<Option<i64>>,
    close: Cell<Option<i64>>,
}

impl IFrameworkView_Impl for View_Impl {
    fn Initialize(&self, application: Ref<CoreApplicationView>) -> Result<()> {
        let application = application.ok()?;
        self.application.replace(Some(application.clone()));
        let events = self.events.clone();
        let activated =
            TypedEventHandler::<CoreApplicationView, IActivatedEventArgs>::new(move |view, _| {
                view.ok()?.CoreWindow()?.Activate()?;
                events.activated.store(true, Ordering::Release);
                Ok(())
            });
        self.activation
            .set(Some(application.Activated(&activated)?));

        let events = self.events.clone();
        let suspending = EventHandler::<SuspendingEventArgs>::new(move |_, args| {
            let deferral = args.ok()?.SuspendingOperation()?.GetDeferral()?;
            let old = events
                .deferral
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(deferral);
            events.suspended.store(true, Ordering::Release);
            if let Some(old) = old {
                old.Complete()?;
            }
            Ok(())
        });
        self.suspension
            .set(Some(CoreApplication::Suspending(&suspending)?));

        let events = self.events.clone();
        let resuming = EventHandler::<IInspectable>::new(move |_, _| {
            events.suspended.store(false, Ordering::Release);
            Ok(())
        });
        self.resumption
            .set(Some(CoreApplication::Resuming(&resuming)?));
        Ok(())
    }

    fn SetWindow(&self, window: Ref<CoreWindow>) -> Result<()> {
        use windows::UI::Core::{CoreWindowActivationState, WindowActivatedEventArgs};
        let window = window.ok()?;
        self.window.replace(Some(window.clone()));
        let events = self.events.clone();
        let activated =
            TypedEventHandler::<CoreWindow, WindowActivatedEventArgs>::new(move |_, args| {
                events.focused.store(
                    args.ok()?.WindowActivationState()? != CoreWindowActivationState::Deactivated,
                    Ordering::Release,
                );
                Ok(())
            });
        self.focus.set(Some(window.Activated(&activated)?));

        let events = self.events.clone();
        let closed = TypedEventHandler::<CoreWindow, CoreWindowEventArgs>::new(move |_, _| {
            events.closed.store(true, Ordering::Release);
            Ok(())
        });
        self.close.set(Some(window.Closed(&closed)?));
        Ok(())
    }

    fn Load(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }

    fn Run(&self) -> Result<()> {
        let window = self
            .window
            .borrow()
            .clone()
            .expect("CoreApplication calls SetWindow");
        let host = Rc::new(Host {
            window,
            events: self.events.clone(),
        });
        while !host.closed() && !self.events.activated.load(Ordering::Acquire) {
            host.pump(true)?;
            if let Some(deferral) = host.suspend_deferral() {
                deferral.Complete()?;
            }
        }
        if !host.closed() {
            HOST.set(Some(host));
            (self.start)();
            HOST.set(None);
        }
        Ok(())
    }

    fn Uninitialize(&self) -> Result<()> {
        if let Some(window) = self.window.take() {
            if let Some(token) = self.focus.take() {
                window.RemoveActivated(token)?;
            }
            if let Some(token) = self.close.take() {
                window.RemoveClosed(token)?;
            }
        }
        if let (Some(application), Some(token)) = (self.application.take(), self.activation.take())
        {
            application.RemoveActivated(token)?;
        }
        if let Some(token) = self.suspension.take() {
            CoreApplication::RemoveSuspending(token)?;
        }
        if let Some(token) = self.resumption.take() {
            CoreApplication::RemoveResuming(token)?;
        }
        Ok(())
    }
}

pub(super) fn run(start: fn()) -> Result<()> {
    // SAFETY: this is the executable's entry thread. Each successful WinRT initialization
    // is balanced by RoUninitialize after CoreApplication returns.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let source: IFrameworkViewSource = ViewSource { start }.into();
    let result = CoreApplication::Run(&source);
    drop(source);
    unsafe { RoUninitialize() };
    result
}
