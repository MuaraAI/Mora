// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
package ai.muara.spike;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Host-lifecycle spike: the ABI is called in bounded chunks on a worker
 * thread, and results are dropped after dispose.
 */
public final class MainActivity extends Activity {
    private static final String TAG = "MoraSpike";
    private static final int CHUNKS = 400;
    private static final long CHUNK_SIZE = 1_000_000L;

    static {
        System.loadLibrary("mora_spike");
    }

    private static native long nativeAdd(long a, long b);

    private static native long nativeChecksumChunk(long start, long end);
    private static native long nativeWorkSlice(long start, long count, long deadlineMs);
    private static native int nativeLog(String message);

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private volatile boolean disposed;
    private TextView label;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        label = new TextView(this);
        label.setText("Mora spike ready");
        setContentView(label);
        long cancelAfter = getIntent().getLongExtra("cancel_after_ms", 0L);
        long sliceDeadline = getIntent().getLongExtra("slice_deadline_ms", 0L);
        int chunks = getIntent().getIntExtra("chunks", CHUNKS);
        Log.i(TAG, "create chunks=" + chunks + " cancel_after_ms=" + cancelAfter
                + " slice_deadline_ms=" + sliceDeadline);
        Log.i(TAG, "asset=" + readAsset());
        int internet = checkSelfPermission(Manifest.permission.INTERNET);
        Log.i(TAG, "permission_INTERNET="
                + (internet == PackageManager.PERMISSION_GRANTED ? "GRANTED" : "DENIED"));
        Log.i(TAG, "native_log=" + (nativeLog("spike native log") == 1 ? "ok" : "bad"));
        if (sliceDeadline != 0L) {
            long deadline = System.currentTimeMillis() + sliceDeadline;
            worker.execute(() -> runSlice(deadline));
        } else {
            worker.execute(() -> runWork(chunks));
        }
        if (cancelAfter > 0L) {
            new Handler(Looper.getMainLooper()).postDelayed(this::finish, cancelAfter);
        }
    }

    private String readAsset() {
        try (InputStream in = getAssets().open("spike.txt");
                BufferedReader reader = new BufferedReader(new InputStreamReader(in))) {
            return reader.readLine();
        } catch (IOException err) {
            return "error:" + err.getMessage();
        }
    }

    private void runSlice(long deadline) {
        for (int chunk = 0; chunk < 4000; chunk++) {
            if (disposed) {
                Log.i(TAG, "cancelled_after_dispose chunk=" + chunk);
                return;
            }
            long start = chunk * CHUNK_SIZE;
            long status = nativeWorkSlice(start, CHUNK_SIZE, deadline);
            if (status < 0) {
                Log.i(TAG, "status=" + status + " chunk=" + chunk);
                return;
            }
        }
        Log.i(TAG, "status=0 chunks=4000");
    }

    private void runWork(int chunks) {
        long total = 0;
        for (int chunk = 0; chunk < chunks; chunk++) {
            if (disposed) {
                Log.i(TAG, "cancelled_after_dispose chunk=" + chunk);
                return;
            }
            long start = chunk * CHUNK_SIZE;
            total += nativeChecksumChunk(start, start + CHUNK_SIZE);
        }
        long added = nativeAdd(19, 23);
        Log.i(TAG, "result=" + total + " add=" + added);
        if (disposed) {
            Log.i(TAG, "dropped_update_after_dispose");
            return;
        }
        final long finalTotal = total;
        final long finalAdded = added;
        runOnUiThread(() -> {
            if (disposed) {
                Log.i(TAG, "dropped_update_after_dispose");
                return;
            }
            label.setText("add=" + finalAdded + " sum=" + finalTotal);
            Log.i(TAG, "ui_updated");
        });
    }

    @Override
    protected void onPause() {
        super.onPause();
        Log.i(TAG, "pause");
    }

    @Override
    protected void onResume() {
        super.onResume();
        Log.i(TAG, "resume");
    }

    @Override
    protected void onDestroy() {
        disposed = true;
        worker.shutdownNow();
        super.onDestroy();
        Log.i(TAG, "destroy");
    }
}
