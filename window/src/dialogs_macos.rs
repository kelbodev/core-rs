//! alert, confirm e prompt della pagina su macOS. WKWebView li mostra solo se il delegato
//! dell'interfaccia li gestisce e quello di wry non lo fa: senza, confirm() risponde subito
//! "no" (Rimuovi, Ripristina e ogni conferma delle estensioni non fanno niente). I metodi si
//! aggiungono alla classe del delegato di wry e il delegato si reimposta, perché WebKit legge
//! i metodi disponibili quando lo riceve.

use std::sync::Mutex;

use block2::Block;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

/// Testi dei pulsanti (ok, annulla, chiudi) dai cataloghi, mandati dalla pagina a ogni
/// cambio di lingua; prima del primo messaggio i dialoghi usano i testi del sistema
pub static LABELS: Mutex<Option<[String; 3]>> = Mutex::new(None);

fn label(i: usize) -> Option<String> {
    LABELS.lock().ok()?.as_ref().map(|l| l[i].clone())
}

// Un NSAlert con il testo della pagina; restituisce il pulsante premuto (0 = il primo)
unsafe fn run(
    message: *mut NSString,
    buttons: &[Option<String>],
    field: Option<&AnyObject>,
) -> isize {
    unsafe {
        let alert: Retained<AnyObject> = msg_send![class!(NSAlert), new];
        if !message.is_null() {
            let _: () = msg_send![&*alert, setMessageText: message];
        }
        for b in buttons {
            // senza testo dai cataloghi: "OK" del sistema per il primo pulsante
            let title = NSString::from_str(b.as_deref().unwrap_or("OK"));
            let _: *mut AnyObject = msg_send![&*alert, addButtonWithTitle: &*title];
        }
        if let Some(f) = field {
            let _: () = msg_send![&*alert, setAccessoryView: f];
            let window: *mut AnyObject = msg_send![&*alert, window];
            let _: () = msg_send![window, setInitialFirstResponder: f];
        }
        let r: isize = msg_send![&*alert, runModal];
        r - 1000 // NSAlertFirstButtonReturn
    }
}

unsafe extern "C-unwind" fn alert(
    _this: *mut AnyObject,
    _cmd: Sel,
    _webview: *mut AnyObject,
    message: *mut NSString,
    _frame: *mut AnyObject,
    done: *mut Block<dyn Fn()>,
) {
    unsafe {
        run(message, &[label(2)], None);
        (*done).call(());
    }
}

unsafe extern "C-unwind" fn confirm(
    _this: *mut AnyObject,
    _cmd: Sel,
    _webview: *mut AnyObject,
    message: *mut NSString,
    _frame: *mut AnyObject,
    done: *mut Block<dyn Fn(Bool)>,
) {
    unsafe {
        let cancel = label(1).unwrap_or_else(|| "Cancel".into());
        let ok = run(message, &[label(0), Some(cancel)], None) == 0;
        (*done).call((Bool::new(ok),));
    }
}

unsafe extern "C-unwind" fn prompt(
    _this: *mut AnyObject,
    _cmd: Sel,
    _webview: *mut AnyObject,
    message: *mut NSString,
    default: *mut NSString,
    _frame: *mut AnyObject,
    done: *mut Block<dyn Fn(*mut NSString)>,
) {
    unsafe {
        let empty = NSString::new();
        let text: &NSString = if default.is_null() { &empty } else { &*default };
        let field: Retained<AnyObject> = msg_send![class!(NSTextField), textFieldWithString: text];
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0));
        let _: () = msg_send![&*field, setFrame: frame];
        let cancel = label(1).unwrap_or_else(|| "Cancel".into());
        let answer = run(message, &[label(0), Some(cancel)], Some(&field));
        if answer == 0 {
            let value: Retained<NSString> = msg_send![&*field, stringValue];
            (*done).call((Retained::as_ptr(&value) as *mut NSString,));
        } else {
            (*done).call((std::ptr::null_mut(),));
        }
    }
}

/// Da chiamare dopo aver creato la webview
pub fn install(webview: &AnyObject) {
    unsafe {
        let delegate: *mut AnyObject = msg_send![webview, UIDelegate];
        if delegate.is_null() {
            return;
        }
        let cls = (*delegate).class() as *const _ as *mut objc2::runtime::AnyClass;
        let methods: [(Sel, Imp, &std::ffi::CStr); 3] = [
            (
                sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:),
                std::mem::transmute::<*const (), Imp>(alert as *const ()),
                c"v@:@@@@?",
            ),
            (
                sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:),
                std::mem::transmute::<*const (), Imp>(confirm as *const ()),
                c"v@:@@@@?",
            ),
            (
                sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:),
                std::mem::transmute::<*const (), Imp>(prompt as *const ()),
                c"v@:@@@@@?",
            ),
        ];
        for (name, imp, types) in methods {
            // se c'è già (una versione di wry che li gestisce) resta quello
            let _ = objc2::ffi::class_addMethod(cls, name, imp, types.as_ptr());
        }
        let _: () = msg_send![webview, setUIDelegate: delegate];
    }
}
