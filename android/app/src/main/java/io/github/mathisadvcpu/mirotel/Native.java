package io.github.mathisadvcpu.mirotel;

/** Fonctions écrites en Rust (crates/android). */
final class Native {
    static {
        System.loadLibrary("mirotel");
        init();
    }

    private Native() {}

    private static native void init();

    /** Une ligne « nom, tabulation, adresse, tabulation, port » par PC. Bloquant. */
    static native String search(int millis);

    /** Numéro de session, ou : -1 injoignable, -2 mauvais code, -3 occupé, -4 version différente. Bloquant. */
    static native long connect(String host, int port, String code, String phone);

    static native boolean isOpen(long session);

    static native void resize(long session, int width, int height);

    /** Bloquant jusqu'à la fin de la projection. Renvoie une erreur ou null. */
    static native String stream(long session, CastService target);

    static native void close(long session);
}
