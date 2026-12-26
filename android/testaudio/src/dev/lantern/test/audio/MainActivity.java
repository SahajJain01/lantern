package dev.lantern.test.audio;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

/** The window Lantern opens: one line of text, nothing else. The sound comes from ToneService. */
public class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView text = new TextView(this);
        text.setText("Lantern audio test");
        setContentView(text);
    }
}
