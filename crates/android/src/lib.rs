//! Partie native de l'application Android : encodage matériel et envoi au PC.
#![cfg(target_os = "android")]

mod encoder;

use jni::{
    JNIEnv,
    objects::{JClass, JObject, JString, JValue},
    sys::{jboolean, jint, jlong, jstring},
};
use mirotel_core::{
    discovery,
    phone::{ConnectError, Link},
};
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
    time::Duration,
};

struct Session {
    link: Arc<Link>,
    /// Taille actuelle de l'écran, qui change quand on tourne le téléphone.
    screen: Mutex<(u32, u32)>,
}

/// Java ne manipule que des numéros : un numéro périmé est simplement ignoré.
static SESSIONS: LazyLock<Mutex<HashMap<i64, Arc<Session>>>> = LazyLock::new(Default::default);
static NEXT: AtomicI64 = AtomicI64::new(1);

fn session(id: jlong) -> Option<Arc<Session>> {
    SESSIONS.lock().unwrap().get(&id).cloned()
}

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_init(_: JNIEnv, _: JClass) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("MiroTel"),
    );
    std::panic::set_hook(Box::new(|p| log::error!("{p}")));
}

/// Une ligne « nom, tabulation, adresse, tabulation, port » par PC trouvé.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_search(
    env: JNIEnv,
    _: JClass,
    millis: jint,
) -> jstring {
    let found = discovery::search(Duration::from_millis(millis.clamp(100, 10_000) as u64)).unwrap_or_default();
    let lines: Vec<String> =
        found.iter().map(|p| format!("{}\t{}\t{}", p.name, p.addr.ip(), p.addr.port())).collect();
    env.new_string(lines.join("\n")).map_or(std::ptr::null_mut(), |s| s.into_raw())
}

/// Numéro de session (> 0) ou code d'erreur (< 0).
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_connect(
    mut env: JNIEnv,
    _: JClass,
    host: JString,
    port: jint,
    code: JString,
    phone: JString,
) -> jlong {
    let (host, code, phone) = (text(&mut env, &host), text(&mut env, &code), text(&mut env, &phone));
    match Link::connect(&host, port as u16, &code, &phone) {
        Ok(link) => {
            let id = NEXT.fetch_add(1, Relaxed);
            SESSIONS.lock().unwrap().insert(id, Arc::new(Session { link, screen: Mutex::new((0, 0)) }));
            id
        }
        Err(ConnectError::Unreachable) => -1,
        Err(ConnectError::WrongCode) => -2,
        Err(ConnectError::Busy) => -3,
        Err(ConnectError::BadVersion) => -4,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_isOpen(
    _: JNIEnv,
    _: JClass,
    id: jlong,
) -> jboolean {
    session(id).is_some_and(|s| !s.link.is_closed()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_resize(
    _: JNIEnv,
    _: JClass,
    id: jlong,
    width: jint,
    height: jint,
) {
    if let Some(s) = session(id)
        && width > 0
        && height > 0
    {
        *s.screen.lock().unwrap() = (width as u32, height as u32);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_close(_: JNIEnv, _: JClass, id: jlong) {
    let removed = SESSIONS.lock().unwrap().remove(&id);
    if let Some(s) = removed {
        s.link.close();
    }
}

/// Encode et envoie l'écran jusqu'à la fin de la session. Appelle
/// `target.onSurface(Surface, largeur, hauteur)` à chaque nouvel encodeur, et
/// `onSurface(null, 0, 0)` avant de fermer l'ancien.
/// Renvoie un message d'erreur, ou null si la session s'est terminée normalement.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_mathisadvcpu_mirotel_Native_stream(
    mut env: JNIEnv,
    _: JClass,
    id: jlong,
    target: JObject,
) -> jstring {
    let Some(s) = session(id) else { return std::ptr::null_mut() };
    let result = encoder::run(&s.link, &s.screen, |surface| {
        env.with_local_frame(8, |env| {
            let null = JObject::null();
            let (surface, w, h) = match surface {
                Some((window, w, h)) => {
                    (unsafe { JObject::from_raw(window.to_surface(env.get_raw())) }, w as jint, h as jint)
                }
                None => (null, 0, 0),
            };
            env.call_method(
                &target,
                "onSurface",
                "(Landroid/view/Surface;II)V",
                &[JValue::Object(&surface), w.into(), h.into()],
            )
            .map(drop)
        })
        .map_err(|e| {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
            e.to_string()
        })
    });
    s.link.close();
    match result {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => {
            log::error!("diffusion interrompue : {e}");
            env.new_string(e).map_or(std::ptr::null_mut(), |s| s.into_raw())
        }
    }
}
