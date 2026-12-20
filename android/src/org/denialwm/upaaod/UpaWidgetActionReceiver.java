package org.denialwm.upaaod;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/**
 * Internal non-exported receiver for Home Screen widget interactive actions
 * (Pet / Snack / Refresh) so external apps cannot forge widget intents.
 */
public class UpaWidgetActionReceiver extends BroadcastReceiver {
    public static final String ACTION_WIDGET_PET = "org.denialwm.upaaod.ACTION_WIDGET_PET";
    public static final String ACTION_WIDGET_SNACK = "org.denialwm.upaaod.ACTION_WIDGET_SNACK";
    public static final String ACTION_REFRESH_WIDGET = "org.denialwm.upaaod.ACTION_REFRESH_WIDGET";

    @Override
    public void onReceive(Context context, Intent intent) {
        if (context == null || intent == null) {
            return;
        }
        String action = intent.getAction();
        if (ACTION_WIDGET_PET.equals(action)) {
            UpaNative.nativeWidgetAction(UpaNative.savePath(context), UpaNative.tzOffsetSecs(), 1);
            UpaWidgetProvider.requestUpdate(context);
        } else if (ACTION_WIDGET_SNACK.equals(action)) {
            UpaNative.nativeWidgetAction(UpaNative.savePath(context), UpaNative.tzOffsetSecs(), 2);
            UpaWidgetProvider.requestUpdate(context);
        } else if (ACTION_REFRESH_WIDGET.equals(action)) {
            UpaWidgetProvider.requestUpdate(context);
        }
    }
}
