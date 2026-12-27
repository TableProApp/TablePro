// What Android gives an app and native code cannot reach by itself. The app calls `start`, then `trust_authorities`,
// before it makes a `Core`.

use std::ffi::c_void;
use std::sync::OnceLock;

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JClass, JObject};
use jni::{EnvUnowned, JavaVM};

static JAVA_VM: OnceLock<JavaVM> = OnceLock::new();

// `app.tablepro.interop.CoreLibrary.start(Context)`. JNA loads the library without a call to `JNI_OnLoad`, and the DNS
// resolver behind mongodb+srv reads the network's servers through the application's Context.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_tablepro_interop_CoreLibrary_start<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    context: JObject<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let vm = env.get_java_vm()?;
        let context = env.new_global_ref(&context)?;
        if JAVA_VM.set(vm.clone()).is_ok() {
            // SAFETY: the first call alone gets here, the VM lives as long as the process, and the reference to the
            // Context is never released.
            unsafe {
                ndk_context::initialize_android_context(
                    vm.get_raw().cast::<c_void>(),
                    context.into_raw().cast::<c_void>(),
                );
            }
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

// Attached until it ends. JNA would otherwise attach and detach the thread, and make a Java `Thread`, on every callback.
pub(crate) fn attach_thread() {
    let Some(vm) = JAVA_VM.get() else {
        return;
    };
    if let Err(error) = vm.attach_current_thread(|_| -> jni::errors::Result<()> { Ok(()) }) {
        tracing::warn!(%error, "could not attach a core thread to the Java VM");
    }
}

/// The phone's certificate authorities, each as DER, which every later connection is checked against. The app calls it
/// again when the phone's store changes. Answers how many could be read.
#[uniffi::export]
fn trust_authorities(certificates: Vec<Vec<u8>>) -> u32 {
    u32::try_from(tablepro_net::tls::trust_authorities(certificates)).unwrap_or(u32::MAX)
}
