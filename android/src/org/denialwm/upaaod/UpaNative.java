package org.denialwm.upaaod;

import android.content.Context;
import java.io.File;
import java.util.TimeZone;

public final class UpaNative {
    public static final int ROOM_W = 240;
    public static final int ROOM_H = 560;
    public static final int AUDIO_SAMPLE_RATE = 24000;

    static {
        System.loadLibrary("upaaod");
    }

    private UpaNative() {}

    public static String savePath(Context ctx) {
        return new File(ctx.getFilesDir(), "pet").getAbsolutePath();
    }

    public static int tzOffsetSecs() {
        return TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 1000;
    }

    public static native long nativeCreate(String savePath, int tzOffsetSecs);
    public static native void nativeDestroy(long handle);
    public static native void nativeSave(long handle);
    public static native void nativePause(long handle);
    public static native boolean nativeResume(long handle);
    public static native boolean nativeHandleBack(long handle);
    public static native int nativeRenderFrame(
        long handle,
        int winW,
        int winH,
        int tzOffsetSecs,
        long elapsedUs,
        int[] outPixels,
        int[] outMeta
    );
    public static native void nativePointerDown(long handle, int winW, int winH, float x, float y);
    public static native void nativePointerMove(long handle, int winW, int winH, float x, float y);
    public static native void nativePointerUp(long handle, int winW, int winH, float x, float y);
    public static native String nativeTakePendingUrl(long handle);
    public static native int nativeRenderAudio(long handle, short[] outPcm, int count);
    public static native void nativeWidgetAction(String savePath, int tzOffsetSecs, int action);
    public static native int nativeRenderWidget(
        String savePath,
        int tzOffsetSecs,
        int widgetW,
        int widgetH,
        int[] outPixels
    );
}
