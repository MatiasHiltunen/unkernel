// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors
package dev.unkernel.android;

import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.os.CancellationSignal;
import android.os.Handler;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.DocumentsContract.Root;
import android.provider.DocumentsProvider;
import android.webkit.MimeTypeMap;

import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.nio.file.FileVisitResult;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.SimpleFileVisitor;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.Arrays;
import java.util.Comparator;
import java.util.Locale;

public final class SharedFilesProvider extends DocumentsProvider {
    static final String ROOT = "shared";
    private static final String[] ROOT_COLUMNS = {
        Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_SUMMARY,
        Root.COLUMN_FLAGS, Root.COLUMN_ICON, Root.COLUMN_AVAILABLE_BYTES
    };
    private static final String[] DOCUMENT_COLUMNS = {
        Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
        Document.COLUMN_FLAGS, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED
    };

    static File folder(Context context) {
        return new File(context.getFilesDir(), "shared");
    }

    @Override public boolean onCreate() {
        return true;
    }

    @Override public Cursor queryRoots(String[] projection) {
        MatrixCursor cursor = new MatrixCursor(projection == null ? ROOT_COLUMNS : projection);
        File root = folder(getContext());
        if (root.mkdirs() || root.isDirectory()) {
            cursor.newRow()
                .add(Root.COLUMN_ROOT_ID, ROOT)
                .add(Root.COLUMN_DOCUMENT_ID, ROOT)
                .add(Root.COLUMN_TITLE, label())
                .add(Root.COLUMN_SUMMARY, "Shared with /mnt/android")
                .add(Root.COLUMN_FLAGS, Root.FLAG_LOCAL_ONLY | Root.FLAG_SUPPORTS_CREATE)
                .add(Root.COLUMN_ICON, R.drawable.ic_unkernel)
                .add(Root.COLUMN_AVAILABLE_BYTES, root.getUsableSpace());
        }
        return cursor;
    }

    @Override public Cursor queryDocument(String id, String[] projection) throws FileNotFoundException {
        MatrixCursor cursor = new MatrixCursor(projection == null ? DOCUMENT_COLUMNS : projection);
        include(cursor, file(id), id);
        return cursor;
    }

    @Override public Cursor queryChildDocuments(String parent, String[] projection, String order)
            throws FileNotFoundException {
        MatrixCursor cursor = new MatrixCursor(projection == null ? DOCUMENT_COLUMNS : projection);
        File[] files = file(parent).listFiles(f -> !Files.isSymbolicLink(f.toPath()));
        if (files == null) throw new FileNotFoundException(parent);
        Arrays.sort(files, Comparator.comparing(File::getName));
        for (File child : files) {
            if (child.isDirectory() || child.isFile()) include(cursor, child, parent + "/" + child.getName());
        }
        cursor.setNotificationUri(getContext().getContentResolver(),
            DocumentsContract.buildChildDocumentsUri(authority(), parent));
        return cursor;
    }

    @Override public boolean isChildDocument(String parent, String child) {
        try {
            return !parent.equals(child) && file(child).toPath().startsWith(file(parent).toPath());
        } catch (FileNotFoundException invalid) {
            return false;
        }
    }

    @Override public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal signal)
            throws FileNotFoundException {
        File document = file(id);
        if (!document.isFile()) throw new FileNotFoundException(id);
        if ("r".equals(mode)) return ParcelFileDescriptor.open(document, ParcelFileDescriptor.MODE_READ_ONLY);
        try {
            return ParcelFileDescriptor.open(document, ParcelFileDescriptor.parseMode(mode),
                new Handler(getContext().getMainLooper()), error -> notifyChildren(id.substring(0, id.lastIndexOf('/'))));
        } catch (IOException failure) {
            throw new FileNotFoundException(failure.getMessage());
        }
    }

    @Override public String createDocument(String parent, String mime, String name)
            throws FileNotFoundException {
        File target = new File(file(parent), validName(name));
        try {
            if (Document.MIME_TYPE_DIR.equals(mime)) Files.createDirectory(target.toPath());
            else Files.createFile(target.toPath());
        } catch (IOException failure) {
            throw new FileNotFoundException(failure.getMessage());
        }
        notifyChildren(parent);
        return parent + "/" + name;
    }

    @Override public String renameDocument(String id, String name) throws FileNotFoundException {
        String parent = parent(id);
        File from = file(id);
        File to = new File(from.getParentFile(), validName(name));
        try {
            Files.move(from.toPath(), to.toPath());
        } catch (IOException failure) {
            throw new FileNotFoundException(failure.getMessage());
        }
        notifyChildren(parent);
        return parent + "/" + name;
    }

    @Override public void deleteDocument(String id) throws FileNotFoundException {
        String parent = parent(id);
        try {
            Files.walkFileTree(file(id).toPath(), new SimpleFileVisitor<Path>() {
                @Override public FileVisitResult visitFile(Path file, BasicFileAttributes attrs)
                        throws IOException {
                    Files.delete(file);
                    return FileVisitResult.CONTINUE;
                }

                @Override public FileVisitResult postVisitDirectory(Path directory, IOException error)
                        throws IOException {
                    if (error != null) throw error;
                    Files.delete(directory);
                    return FileVisitResult.CONTINUE;
                }
            });
        } catch (IOException failure) {
            throw new FileNotFoundException(failure.getMessage());
        }
        notifyChildren(parent);
    }

    private File file(String id) throws FileNotFoundException {
        File root = folder(getContext());
        if (!root.isDirectory() && !root.mkdirs() && !root.isDirectory()) {
            throw new FileNotFoundException(ROOT);
        }
        if (ROOT.equals(id)) return root;
        if (!id.startsWith(ROOT + "/")) throw new FileNotFoundException(id);
        File path = root;
        for (String name : id.substring(ROOT.length() + 1).split("/", -1)) {
            path = new File(path, validName(name));
            if (Files.isSymbolicLink(path.toPath())) throw new FileNotFoundException(id);
        }
        if (!path.exists()) throw new FileNotFoundException(id);
        return path;
    }

    private static String validName(String name) throws FileNotFoundException {
        if (name.isEmpty() || ".".equals(name) || "..".equals(name) ||
                name.indexOf('/') >= 0 || name.indexOf('\0') >= 0) {
            throw new FileNotFoundException("Invalid document name");
        }
        return name;
    }

    private static String parent(String id) throws FileNotFoundException {
        int slash = id.lastIndexOf('/');
        if (slash <= 0) throw new FileNotFoundException(id);
        return id.substring(0, slash);
    }

    private void include(MatrixCursor cursor, File file, String id) {
        boolean directory = file.isDirectory();
        int flags = directory ? Document.FLAG_DIR_SUPPORTS_CREATE : Document.FLAG_SUPPORTS_WRITE;
        if (!ROOT.equals(id)) flags |= Document.FLAG_SUPPORTS_DELETE | Document.FLAG_SUPPORTS_RENAME;
        cursor.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, id)
            .add(Document.COLUMN_DISPLAY_NAME, ROOT.equals(id) ? label() : file.getName())
            .add(Document.COLUMN_MIME_TYPE, directory ? Document.MIME_TYPE_DIR : mime(file))
            .add(Document.COLUMN_FLAGS, flags)
            .add(Document.COLUMN_SIZE, directory ? null : file.length())
            .add(Document.COLUMN_LAST_MODIFIED, file.lastModified());
    }

    private static String mime(File file) {
        String name = file.getName();
        int dot = name.lastIndexOf('.');
        String type = dot < 0 ? null : MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(name.substring(dot + 1).toLowerCase(Locale.ROOT));
        return type == null ? "application/octet-stream" : type;
    }

    private String authority() {
        return getContext().getPackageName() + ".files";
    }

    private String label() {
        Context context = getContext();
        return context.getApplicationInfo().loadLabel(context.getPackageManager()).toString();
    }

    private void notifyChildren(String id) {
        getContext().getContentResolver().notifyChange(
            DocumentsContract.buildChildDocumentsUri(authority(), id), null);
    }
}
