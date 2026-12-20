package org.denialwm.upaaod;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.os.Bundle;
import android.util.Log;
import android.widget.RemoteViews;

public class UpaWidgetProvider extends AppWidgetProvider {
    private static final String TAG = "UpaWidget";

    public static void requestUpdate(Context ctx) {
        AppWidgetManager mgr = AppWidgetManager.getInstance(ctx);
        int[] ids = mgr.getAppWidgetIds(new ComponentName(ctx, UpaWidgetProvider.class));
        if (ids != null && ids.length > 0) {
            updateAll(ctx, mgr, ids);
        }
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        super.onReceive(context, intent);
        String action = intent != null ? intent.getAction() : null;
        if (Intent.ACTION_BOOT_COMPLETED.equals(action)
                || Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)
                || Intent.ACTION_TIME_CHANGED.equals(action)
                || Intent.ACTION_TIMEZONE_CHANGED.equals(action)) {
            requestUpdate(context);
        }
    }

    @Override
    public void onUpdate(Context context, AppWidgetManager mgr, int[] appWidgetIds) {
        updateAll(context, mgr, appWidgetIds);
    }

    @Override
    public void onAppWidgetOptionsChanged(
        Context context,
        AppWidgetManager mgr,
        int appWidgetId,
        Bundle newOptions
    ) {
        updateOne(context, mgr, appWidgetId, newOptions);
    }

    private static void updateAll(Context ctx, AppWidgetManager mgr, int[] ids) {
        for (int id : ids) {
            Bundle opts = mgr.getAppWidgetOptions(id);
            updateOne(ctx, mgr, id, opts);
        }
    }

    private static void updateOne(Context ctx, AppWidgetManager mgr, int widgetId, Bundle opts) {
        int minW = opts != null ? opts.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 160) : 160;
        int minH = opts != null ? opts.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT, 160) : 160;
        if (minW <= 0) minW = 160;
        if (minH <= 0) minH = 160;

        int[] pixels = new int[UpaNative.ROOM_W * UpaNative.ROOM_H];
        int cropH = UpaNative.nativeRenderWidget(
            UpaNative.savePath(ctx),
            UpaNative.tzOffsetSecs(),
            minW,
            minH,
            pixels
        );
        if (cropH <= 0) {
            return;
        }

        // Pre-scale 2x nearest-neighbor so the launcher displays razor-sharp pixel art
        // while staying safely below Android's RemoteViews Binder transaction limits.
        Bitmap raw = Bitmap.createBitmap(UpaNative.ROOM_W, cropH, Bitmap.Config.ARGB_8888);
        raw.setPixels(pixels, 0, UpaNative.ROOM_W, 0, 0, UpaNative.ROOM_W, cropH);

        int scale = cropH <= 280 ? 2 : 1;
        Bitmap crisp;
        if (scale > 1) {
            Bitmap scaled = Bitmap.createBitmap(
                UpaNative.ROOM_W * scale,
                cropH * scale,
                Bitmap.Config.ARGB_8888
            );
            Canvas c = new Canvas(scaled);
            Paint p = new Paint();
            p.setFilterBitmap(false);
            p.setDither(false);
            c.drawBitmap(
                raw,
                new Rect(0, 0, UpaNative.ROOM_W, cropH),
                new Rect(0, 0, scaled.getWidth(), scaled.getHeight()),
                p
            );
            raw.recycle();
            crisp = scaled.copy(Bitmap.Config.ARGB_8888, false);
            scaled.recycle();
        } else {
            crisp = raw.copy(Bitmap.Config.ARGB_8888, false);
            raw.recycle();
        }

        Intent launch = new Intent(ctx, MainActivity.class);
        launch.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        PendingIntent pi = PendingIntent.getActivity(
            ctx,
            widgetId,
            launch,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        RemoteViews views = new RemoteViews(ctx.getPackageName(), R.layout.upa_widget);
        views.setOnClickPendingIntent(R.id.widget_root, pi);
        views.setOnClickPendingIntent(R.id.widget_room, pi);

        Intent petIntent = new Intent(ctx, UpaWidgetActionReceiver.class);
        petIntent.setAction(UpaWidgetActionReceiver.ACTION_WIDGET_PET);
        PendingIntent petPi = PendingIntent.getBroadcast(
            ctx,
            widgetId * 4 + 1,
            petIntent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
        views.setOnClickPendingIntent(R.id.widget_btn_pet, petPi);

        Intent snackIntent = new Intent(ctx, UpaWidgetActionReceiver.class);
        snackIntent.setAction(UpaWidgetActionReceiver.ACTION_WIDGET_SNACK);
        PendingIntent snackPi = PendingIntent.getBroadcast(
            ctx,
            widgetId * 4 + 2,
            snackIntent,
            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
        views.setOnClickPendingIntent(R.id.widget_btn_snack, snackPi);

        views.setImageViewBitmap(R.id.widget_room, crisp);

        try {
            mgr.updateAppWidget(widgetId, views);
        } catch (RuntimeException e) {
            Log.w(TAG, "Scaled widget bitmap rejected, falling back to 1x", e);
            Bitmap small = Bitmap.createBitmap(UpaNative.ROOM_W, cropH, Bitmap.Config.ARGB_8888);
            small.setPixels(pixels, 0, UpaNative.ROOM_W, 0, 0, UpaNative.ROOM_W, cropH);
            views.setImageViewBitmap(R.id.widget_room, small);
            mgr.updateAppWidget(widgetId, views);
        }
    }
}
