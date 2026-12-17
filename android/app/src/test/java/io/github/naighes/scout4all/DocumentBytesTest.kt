package io.github.naighes.scout4all

import android.net.Uri
import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** The bytes of a document read at a place for the core (TODO/021). */
@RunWith(RobolectricTestRunner::class)
class DocumentBytesTest {
    private val file by lazy { File(app.cacheDir, "clip.mov").apply { writeBytes(ByteArray(10) { it.toByte() }) } }
    private val bytes by lazy { DocumentBytes(app) }

    @Test
    fun theBytesAskedFewerAtTheEnd() {
        val path = Uri.fromFile(file).toString()
        assertArrayEquals(byteArrayOf(2, 3, 4), bytes.readAt(path, 2u, 3u))
        assertArrayEquals(byteArrayOf(8, 9), bytes.readAt(path, 8u, 16u))
        assertArrayEquals(byteArrayOf(), bytes.readAt(path, 12u, 4u))
    }

    @Test
    fun noneFromADocumentNotThere() {
        assertNull(bytes.readAt(Uri.fromFile(File(app.cacheDir, "gone.mov")).toString(), 0u, 4u))
        assertNull(bytes.readAt("content://nobody/document/1", 0u, 4u))
    }
}
