package io.barangsejuk.kino

object KinoBridge {
    init {
        System.loadLibrary("kino_ffi")
    }

    external fun startServer(dataDir: String): Int
}
