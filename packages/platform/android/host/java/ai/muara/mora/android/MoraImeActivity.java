// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI
package ai.muara.mora.android;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import java.nio.charset.StandardCharsets;

public final class MoraImeActivity extends NativeActivity implements TextWatcher {
    private EditText editor;
    private View canvas;
    private boolean seeding;
    private volatile boolean clipboardFocused;

    @Override
    public void onWindowFocusChanged(boolean focused) {
        clipboardFocused = focused;
        super.onWindowFocusChanged(focused);
    }

    @Override
    protected void onPause() {
        clipboardFocused = false;
        super.onPause();
    }

    static {
        System.loadLibrary("mora_native");
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        if (savedInstanceState != null) {
            lastPermissionRequest = Math.max(lastPermissionRequest,
                savedInstanceState.getInt(PERMISSION_SEQUENCE));
        }
        super.onCreate(savedInstanceState);
        FrameLayout content = findViewById(android.R.id.content);
        canvas = content.getChildAt(0);
        canvas.setFocusableInTouchMode(true);
        editor = new EditText(this);
        editor.setAlpha(0f);
        editor.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        editor.setSingleLine(true);
        editor.setInputType(InputType.TYPE_CLASS_TEXT);
        editor.setImeOptions(EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        editor.setOnEditorActionListener((view, action, event) -> {
            if (multilineMode) {
                return false;
            }
            boolean enter = event != null && event.getKeyCode() == KeyEvent.KEYCODE_ENTER
                    && event.hasNoModifiers();
            if (action != EditorInfo.IME_ACTION_DONE && !enter) {
                return false;
            }
            if (event == null || event.getAction() == KeyEvent.ACTION_UP) {
                closeEditor();
            }
            return true;
        });
        editor.setOnFocusChangeListener((view, focused) -> nativeImeEdit(null, focused));
        editor.addTextChangedListener(this);
        // The Mora canvas draws the field; this view supplies Android's InputConnection.
        addContentView(editor, new FrameLayout.LayoutParams(1, 1, Gravity.BOTTOM | Gravity.END));
        canvas.requestFocus();
    }

    @Override public void beforeTextChanged(CharSequence value, int start, int count, int after) {}
    @Override public void onTextChanged(CharSequence value, int start, int before, int count) {}
    @Override public void afterTextChanged(Editable value) {
        if (!seeding && editor.hasFocus()) {
            nativeImeEdit(value.toString().getBytes(StandardCharsets.UTF_8), true);
        }
    }

    private boolean multilineMode;

    private void closeEditor() {
        InputMethodManager ime = getSystemService(InputMethodManager.class);
        ime.hideSoftInputFromWindow(editor.getWindowToken(), 0);
        canvas.requestFocus();
    }

    // Called by the native event thread; a null seed is a hide request.
    private void requestMoraIme(byte[] seed, int maxBytes, boolean multiline) {
        runOnUiThread(() -> {
            try {
                applyImeRequest(seed, maxBytes, multiline);
            } finally {
                nativeImeDone(editor != null && editor.hasFocus());
            }
        });
    }

    private void applyImeRequest(byte[] seed, int maxBytes, boolean multiline) {
        if (isFinishing() || isDestroyed()) {
            return;
        }
        if (seed == null) {
            closeEditor();
            return;
        }
        if (!editor.hasFocus()) {
            multilineMode = multiline;
            editor.setSingleLine(!multiline);
            editor.setInputType(multiline
                    ? InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                    : InputType.TYPE_CLASS_TEXT);
            editor.setImeOptions(multiline
                    ? EditorInfo.IME_FLAG_NO_EXTRACT_UI
                    : EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
            editor.setFilters(new InputFilter[] {
                (source, start, end, dest, dstart, dend) -> {
                    if (end - start <= maxBytes) {
                        String insert = source.subSequence(start, end).toString();
                        String candidate = dest.subSequence(0, dstart) + insert
                                + dest.subSequence(dend, dest.length());
                        if (candidate.indexOf('\0') < 0
                                && candidate.getBytes(StandardCharsets.UTF_8).length <= maxBytes) {
                            return null;
                        }
                    }
                    return dest.subSequence(dstart, dend);
                }
            });
            seeding = true;
            editor.setText(new String(seed, StandardCharsets.UTF_8));
            editor.setSelection(editor.length());
            seeding = false;
            if (!editor.requestFocus()) {
                return;
            }
        }
        editor.post(() -> {
            if (!isFinishing() && !isDestroyed() && editor.hasFocus()) {
                getSystemService(InputMethodManager.class)
                        .showSoftInput(editor, InputMethodManager.SHOW_IMPLICIT);
            }
        });
    }

    private static int lastPermissionRequest;
    private int activePermissionRequest;
    private static final String PERMISSION_SEQUENCE = "mora.permission.sequence";

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putInt(PERMISSION_SEQUENCE, lastPermissionRequest);
    }
    private static final int CLIPBOARD_LIMIT = 64 * 1024;

    // ClipboardManager and checkSelfPermission are synchronous system services.
    private byte[] moraService(int operation, byte[] input) {
        if (operation == 0 || operation == 1) {
            if (!clipboardFocused) return null;
            ClipboardManager clipboard = getSystemService(ClipboardManager.class);
            if (clipboard == null) return null;
            if (operation == 1) {
                clipboard.setPrimaryClip(ClipData.newPlainText("", new String(input, StandardCharsets.UTF_8)));
                return new byte[0];
            }
            ClipData clip = clipboard.getPrimaryClip();
            if (clip == null || clip.getItemCount() == 0) return null;
            CharSequence text = clip.getItemAt(0).getText();
            if (text == null || text.length() > CLIPBOARD_LIMIT) return null;
            byte[] bytes = text.toString().getBytes(StandardCharsets.UTF_8);
            return bytes.length <= CLIPBOARD_LIMIT ? bytes : null;
        }

        String permission = new String(input, StandardCharsets.UTF_8);
        if (operation == 2) {
            return new byte[] { (byte) (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED ? 1 : 2) };
        }
        if (operation == 3) {
            runOnUiThread(() -> {
                if (isFinishing() || isDestroyed()) {
                    nativePermissionResult(3);
                    return;
                }
                try {
                    activePermissionRequest = ++lastPermissionRequest;
                    requestPermissions(new String[] { permission }, activePermissionRequest);
                } catch (IllegalArgumentException | SecurityException failure) {
                    activePermissionRequest = 0;
                    nativePermissionResult(3);
                }
            });
            return new byte[0];
        }
        return null;
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if (activePermissionRequest != 0 && requestCode == activePermissionRequest) {
            activePermissionRequest = 0;
            nativePermissionResult(results.length == 0 ? 3 :
                results[0] == PackageManager.PERMISSION_GRANTED ? 1 : 2);
        }
    }

    private native void nativePermissionResult(int result);
    private native void nativeImeEdit(byte[] value, boolean focused);
    private native void nativeImeDone(boolean focused);
}
