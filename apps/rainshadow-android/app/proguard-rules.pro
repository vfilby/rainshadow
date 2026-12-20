# Rust calls back into Kotlin by name over JNI (crates/rainshadow-ffi/src/jni.rs):
# Native.Callback.onResult(boolean, byte[]) on whatever object Kotlin handed it.
-keep class com.eff3.rainshadow.core.Native { *; }
-keep interface com.eff3.rainshadow.core.Native$Callback { *; }
-keepclassmembers class * implements com.eff3.rainshadow.core.Native$Callback {
    void onResult(boolean, byte[]);
}
# The UnifiedPush connector finds the app's PushService by its manifest entry.
-keep class com.eff3.rainshadow.push.PushServiceImpl { *; }
