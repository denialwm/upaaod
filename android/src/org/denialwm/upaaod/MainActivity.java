package org.denialwm.upaaod;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Rect;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.view.Choreographer;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

public class MainActivity extends Activity
        implements SurfaceHolder.Callback, Choreographer.FrameCallback {

    private static final int AUDIO_IDLE_SLEEP_MS = 25;
    private static final int AUDIO_PAUSE_AFTER_SILENT_TICKS = 80; // ~2.0s at 25ms/tick

    private SurfaceView surfaceView;
    private SurfaceHolder surfaceHolder;
    private volatile long nativeHandle = 0;
    private long startNanos = 0;
    private boolean running = false;
    private boolean surfaceReady = false;
    private int surfaceW = 0;
    private int surfaceH = 0;

    private final int[] pixelBuf = new int[UpaNative.ROOM_W * UpaNative.ROOM_H];
    // [vis_h, dst_x, dst_w, night, haptic, lan_active]
    private final int[] metaBuf = new int[6];
    private Bitmap frameBitmap = null;
    private int frameBitmapH = 0;
    private final Paint crispPaint = new Paint();
    private final Rect srcRect = new Rect();
    private final Rect dstRect = new Rect();
    private WifiManager.MulticastLock multicastLock = null;
    private boolean lanActiveState = false;
    private final Object audioTrackLock = new Object();
    private volatile boolean audioRunning = false;
    private volatile AudioTrack activeAudioTrack = null;
    private Thread audioThread = null;
    private Vibrator vibrator = null;
    private Object backCallback = null;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        if (Build.VERSION.SDK_INT >= 30) {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
            getWindow().setAttributes(lp);
        } else if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(lp);
        }

        crispPaint.setFilterBitmap(false);
        crispPaint.setDither(false);

        surfaceView = new SurfaceView(this);
        surfaceView.setKeepScreenOn(false);
        surfaceHolder = surfaceView.getHolder();
        surfaceHolder.addCallback(this);
        surfaceView.setOnTouchListener((v, ev) -> handleTouch(ev));

        setContentView(surfaceView);
        applyImmersiveUi();

        if (Build.VERSION.SDK_INT >= 33) {
            backCallback = Api33Back.register(this, this::handleBackNavigation);
        }

        startNanos = SystemClock.elapsedRealtimeNanos();
        nativeHandle = UpaNative.nativeCreate(UpaNative.savePath(this), UpaNative.tzOffsetSecs());
        vibrator = (Vibrator) getSystemService(Context.VIBRATOR_SERVICE);
    }

    private void handleBackNavigation() {
        long handle = nativeHandle;
        if (handle != 0 && UpaNative.nativeHandleBack(handle)) {
            return;
        }
        finish();
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        long handle = nativeHandle;
        if (handle != 0 && UpaNative.nativeHandleBack(handle)) {
            return;
        }
        super.onBackPressed();
    }

    private void startAudioThread() {
        if (audioRunning || audioThread != null || nativeHandle == 0) {
            return;
        }
        final long handle = nativeHandle;
        audioRunning = true;
        audioThread = new Thread(() -> {
            AudioTrack track = null;
            try {
                int minBuf = AudioTrack.getMinBufferSize(
                    UpaNative.AUDIO_SAMPLE_RATE,
                    AudioFormat.CHANNEL_OUT_MONO,
                    AudioFormat.ENCODING_PCM_16BIT
                );
                int bufBytes = Math.max(minBuf, 2048);
                track = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_GAME)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build())
                    .setAudioFormat(new AudioFormat.Builder()
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setSampleRate(UpaNative.AUDIO_SAMPLE_RATE)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                        .build())
                    .setBufferSizeInBytes(bufBytes)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .build();

                synchronized (audioTrackLock) {
                    if (!audioRunning || nativeHandle != handle) {
                        return;
                    }
                    activeAudioTrack = track;
                }

                boolean trackPlaying = false;
                int silentTicks = 0;
                short[] pcm = new short[512];
                while (audioRunning && nativeHandle == handle) {
                    int n = UpaNative.nativeRenderAudio(handle, pcm, pcm.length);
                    if (n > 0) {
                        silentTicks = 0;
                        if (!trackPlaying) {
                            synchronized (audioTrackLock) {
                                if (!audioRunning || nativeHandle != handle) {
                                    break;
                                }
                                track.play();
                                trackPlaying = true;
                            }
                        }
                        if (!audioRunning || nativeHandle != handle) {
                            break;
                        }
                        int written = track.write(pcm, 0, n);
                        if (written < 0) {
                            break;
                        }
                    } else {
                        if (trackPlaying) {
                            silentTicks++;
                            if (silentTicks >= AUDIO_PAUSE_AFTER_SILENT_TICKS) {
                                synchronized (audioTrackLock) {
                                    if (audioRunning && activeAudioTrack == track) {
                                        try {
                                            track.pause();
                                            track.flush();
                                        } catch (Exception ignored) {
                                        }
                                    }
                                }
                                trackPlaying = false;
                                silentTicks = 0;
                            }
                        }
                        try {
                            Thread.sleep(AUDIO_IDLE_SLEEP_MS);
                        } catch (InterruptedException ignored) {
                            if (!audioRunning || nativeHandle != handle) {
                                break;
                            }
                        }
                    }
                }
            } catch (Exception ignored) {
            } finally {
                synchronized (audioTrackLock) {
                    if (activeAudioTrack == track) {
                        activeAudioTrack = null;
                    }
                }
                if (track != null) {
                    try {
                        track.pause();
                    } catch (Exception ignored) {
                    }
                    try {
                        track.flush();
                    } catch (Exception ignored) {
                    }
                    try {
                        track.stop();
                    } catch (Exception ignored) {
                    }
                    try {
                        track.release();
                    } catch (Exception ignored) {
                    }
                }
            }
        }, "upaaod-audio");
        audioThread.start();
    }

    private void stopAudioThread() {
        synchronized (audioTrackLock) {
            audioRunning = false;
            AudioTrack track = activeAudioTrack;
            if (track != null) {
                try {
                    track.pause();
                } catch (Exception ignored) {
                }
                try {
                    track.flush();
                } catch (Exception ignored) {
                }
                try {
                    track.stop();
                } catch (Exception ignored) {
                }
            }
        }
        Thread t = audioThread;
        if (t != null) {
            t.interrupt();
            while (t.isAlive()) {
                try {
                    t.join();
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
            audioThread = null;
        }
    }

    private void playHaptic(int cue) {
        if (cue <= 0) {
            return;
        }
        try {
            if (vibrator != null && vibrator.hasVibrator()) {
                long ms = cue == 5 ? 30 : (cue == 3 ? 18 : 12);
                int amp = cue == 5 ? 160 : (cue == 2 ? 75 : 110);
                vibrator.vibrate(VibrationEffect.createOneShot(ms, amp));
            } else if (surfaceView != null) {
                surfaceView.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
            }
        } catch (Exception ignored) {
        }
    }

    private void applyImmersiveUi() {
        if (Build.VERSION.SDK_INT >= 30) {
            Api30Ui.apply(this);
        } else {
            applyLegacyImmersiveUi();
        }
    }

    @SuppressWarnings("deprecation")
    private void applyLegacyImmersiveUi() {
        View decor = getWindow().getDecorView();
        decor.setSystemUiVisibility(
            View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
        );
    }

    private void acquireMulticastLock() {
        try {
            if (multicastLock == null) {
                WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    multicastLock = wm.createMulticastLock("upaaod-lan");
                    multicastLock.setReferenceCounted(false);
                }
            }
            if (multicastLock != null && !multicastLock.isHeld()) {
                multicastLock.acquire();
            }
            lanActiveState = true;
        } catch (Exception ignored) {
        }
    }

    private void releaseMulticastLock() {
        lanActiveState = false;
        try {
            if (multicastLock != null && multicastLock.isHeld()) {
                multicastLock.release();
            }
        } catch (Exception ignored) {
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        applyImmersiveUi();
        if (nativeHandle == 0) {
            startNanos = SystemClock.elapsedRealtimeNanos();
            nativeHandle = UpaNative.nativeCreate(UpaNative.savePath(this), UpaNative.tzOffsetSecs());
        } else {
            UpaNative.nativeResume(nativeHandle);
        }
        running = true;
        startAudioThread();
        Choreographer.getInstance().postFrameCallback(this);
    }

    @Override
    protected void onPause() {
        super.onPause();
        running = false;
        stopAudioThread();
        Choreographer.getInstance().removeFrameCallback(this);
        long handle = nativeHandle;
        if (handle != 0) {
            UpaNative.nativePause(handle);
        }
        releaseMulticastLock();
        // Immediately refresh the home screen status widget so it reflects any
        // feeding, petting, hat, prop, room, or companion changes right away.
        UpaWidgetProvider.requestUpdate(this);
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        running = false;
        Choreographer.getInstance().removeFrameCallback(this);
        if (Build.VERSION.SDK_INT >= 33 && backCallback != null) {
            Api33Back.unregister(this, backCallback);
            backCallback = null;
        }
        long handle = nativeHandle;
        nativeHandle = 0;
        stopAudioThread();
        releaseMulticastLock();
        if (handle != 0) {
            UpaNative.nativeDestroy(handle);
        }
        if (frameBitmap != null) {
            frameBitmap.recycle();
            frameBitmap = null;
        }
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        surfaceReady = true;
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        surfaceReady = true;
        surfaceW = width;
        surfaceH = height;
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        surfaceReady = false;
    }

    private boolean handleTouch(MotionEvent ev) {
        long handle = nativeHandle;
        if (handle == 0 || surfaceW <= 0 || surfaceH <= 0) {
            return false;
        }
        float x = ev.getX();
        float y = ev.getY();
        switch (ev.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                UpaNative.nativePointerDown(handle, surfaceW, surfaceH, x, y);
                return true;
            case MotionEvent.ACTION_MOVE:
                UpaNative.nativePointerMove(handle, surfaceW, surfaceH, x, y);
                return true;
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_CANCEL:
                UpaNative.nativePointerUp(handle, surfaceW, surfaceH, x, y);
                checkPendingUrl();
                return true;
            default:
                return false;
        }
    }

    private void checkPendingUrl() {
        long handle = nativeHandle;
        if (handle == 0) return;
        String url = UpaNative.nativeTakePendingUrl(handle);
        if (url != null && !url.isEmpty()) {
            try {
                Intent intent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
                startActivity(intent);
            } catch (Exception ignored) {
            }
        }
    }

    @Override
    public void doFrame(long frameTimeNanos) {
        if (!running) {
            return;
        }
        long handle = nativeHandle;
        if (surfaceReady && handle != 0 && surfaceW > 0 && surfaceH > 0) {
            long elapsedUs = (SystemClock.elapsedRealtimeNanos() - startNanos) / 1000L;
            if (elapsedUs < 0) elapsedUs = 0;

            int visH = UpaNative.nativeRenderFrame(
                handle,
                surfaceW,
                surfaceH,
                UpaNative.tzOffsetSecs(),
                elapsedUs,
                pixelBuf,
                metaBuf
            );
            if (visH > 0) {
                if (frameBitmap == null || frameBitmapH != visH) {
                    if (frameBitmap != null) frameBitmap.recycle();
                    frameBitmap = Bitmap.createBitmap(UpaNative.ROOM_W, visH, Bitmap.Config.ARGB_8888);
                    frameBitmapH = visH;
                }
                frameBitmap.setPixels(pixelBuf, 0, UpaNative.ROOM_W, 0, 0, UpaNative.ROOM_W, visH);

                int dstX = metaBuf[1];
                int dstW = metaBuf[2];
                boolean night = metaBuf[3] != 0;
                playHaptic(metaBuf[4]);

                boolean lanActive = metaBuf[5] != 0;
                if (lanActive != lanActiveState) {
                    if (lanActive) {
                        acquireMulticastLock();
                    } else {
                        releaseMulticastLock();
                    }
                }

                Canvas canvas = surfaceHolder.lockCanvas();
                if (canvas != null) {
                    try {
                        if (dstX > 0) {
                            canvas.drawColor(night ? Color.rgb(22, 19, 32) : Color.rgb(226, 206, 186));
                        }
                        srcRect.set(0, 0, UpaNative.ROOM_W, visH);
                        dstRect.set(dstX, 0, dstX + dstW, surfaceH);
                        canvas.drawBitmap(frameBitmap, srcRect, dstRect, crispPaint);
                    } finally {
                        surfaceHolder.unlockCanvasAndPost(canvas);
                    }
                }
            }
            checkPendingUrl();
        }
        Choreographer.getInstance().postFrameCallback(this);
    }

    private static final class Api30Ui {
        static void apply(Activity activity) {
            activity.getWindow().setDecorFitsSystemWindows(false);
            WindowInsetsController controller = activity.getWindow().getInsetsController();
            if (controller != null) {
                controller.setSystemBarsBehavior(
                    WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                );
            }
        }
    }

    private static final class Api33Back {
        static Object register(Activity activity, Runnable onBack) {
            OnBackInvokedCallback cb = onBack::run;
            activity.getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                cb
            );
            return cb;
        }

        static void unregister(Activity activity, Object cb) {
            if (cb instanceof OnBackInvokedCallback) {
                activity.getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(
                    (OnBackInvokedCallback) cb
                );
            }
        }
    }
}
