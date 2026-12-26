package com.mesa.patcher

import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import android.provider.DocumentsContract
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.togetherWith
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import kotlinx.coroutines.delay
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Inventory2
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.RadioButtonUnchecked
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Save
import androidx.compose.material.icons.outlined.FileOpen
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.automirrored.outlined.ArrowForward
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material.icons.outlined.ChevronRight
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.unit.Constraints
import kotlin.math.roundToInt
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.foundation.shape.RoundedCornerShape
import java.io.File
import java.io.FileOutputStream
import java.io.ByteArrayInputStream
import java.util.zip.ZipFile
import java.util.zip.ZipInputStream

data class LocalMesaDriverMetadata(
    val name: String,
    val packageVersion: String,
    val mesaVersion: String,
    val description: String,
    val soc: String,
    val gpu: String,
    val devices: List<String>,
    val abis: List<String>,
    val drivers: List<String>,
    val libraryCount: Int
)

data class MesaDriverPackage(
    val id: String, val name: String, val version: String,
    val description: String, val changelog: String,
    val abi: List<String>, val targets: List<String>,
    val fileSizeBytes: Long, val sha256: String, val downloadUrl: String,
    val minimumPatcherVersion: String, val maintainer: String, val sourceUrl: String
)
interface NativeProgressListener {
    fun onProgress(message: String)
}

class MainActivity : ComponentActivity() {
    private var sourceName by mutableStateOf("Not selected")
    private var packageDisplayName by mutableStateOf("Not selected")
    private var outputDisplayName by mutableStateOf("Not selected")
    private var inspectionText by mutableStateOf("Patch details will appear here.")
    private var statusText by mutableStateOf("Choose a vendor image, a driver ZIP, and where to save the patched image.")
    private var busy by mutableStateOf(false)
    private var repositoryOpen by mutableStateOf(false)
    private var onlineRepositoryOpen by mutableStateOf(false)
    private var repositoryPackages by mutableStateOf<List<MesaDriverPackage>>(emptyList())
    private var repositoryLoading by mutableStateOf(false)
    private var repositoryError by mutableStateOf<String?>(null)
    private var repositoryVersion by mutableStateOf("—")
    private var repositoryUpdatedAt by mutableStateOf("—")
    private var repositoryDownloading by mutableStateOf(false)
    private var repositoryDownloadPercent by mutableIntStateOf(0)
    private var repositoryDownloadStatus by mutableStateOf("")
    @Volatile private var repositoryDownloadConnection: java.net.HttpURLConnection? = null
    @Volatile private var repositoryDownloadCancelled = false
    private var progressPercent by mutableIntStateOf(0)
    private var packageReady by mutableStateOf(false)
    private var localDriverFiles by mutableStateOf<List<File>>(emptyList())
    private var localDriverMetadata by mutableStateOf<Map<String, LocalMesaDriverMetadata>>(emptyMap())
    private var selectedDriverPath by mutableStateOf<String?>(null)
    private var imageReady by mutableStateOf(false)
    private var engineReady by mutableStateOf(false)
    private var sourceUri: Uri? = null
    private var packageUri: Uri? = null
    private var outputUri: Uri? = null

    private external fun nativeImportPatch(archivePath: String, outputDir: String, profilePath: String): String
    private external fun nativePatchImage(inputPath: String, outputPath: String, payloadRoot: String, profilePath: String, targetFilesystem: String, outputFormat: String, compression: String, compressionLevel: Int, fixedTimestamp: String, progressListener: NativeProgressListener): String

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        try {
            System.loadLibrary("mesa_vendor_patcher")
            engineReady = true
        } catch (error: UnsatisfiedLinkError) {
            inspectionText = "Rust engine unavailable: ${error.message ?: "Native library could not be loaded."}"
        }
        try {
            copyAsset("device_profiles/device-profile.json", File(filesDir, "device-profile.json"))
        } catch (error: Exception) {
            engineReady = false
            inspectionText = "Device profile unavailable: ${error.message ?: "Could not load device profile."}"
        }
        refreshLocalDriverLibrary()
        setContent {
            MesaTheme {
                BackHandler(enabled = repositoryOpen || onlineRepositoryOpen) {
                    if (onlineRepositoryOpen) {
                        onlineRepositoryOpen = false
                    } else {
                        repositoryOpen = false
                    }
                }
                AnimatedContent(
                    targetState = repositoryOpen,
                    transitionSpec = {
                        (fadeIn(tween(180, easing = FastOutSlowInEasing)) + slideInVertically(
                            animationSpec = spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow)
                        ) { it / 16 }) togetherWith
                            (fadeOut(tween(120, easing = FastOutSlowInEasing)) + slideOutVertically(
                                animationSpec = spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMedium)
                            ) { -it / 28 })
                    },
                    label = "mainPageTransition"
                ) { showDrivers ->
                    if (showDrivers) {
                    MesaRepositoryScreen(
                        packages = repositoryPackages, loading = repositoryLoading, error = repositoryError,
                        catalogVersion = repositoryVersion, updatedAt = repositoryUpdatedAt,
                        onRefresh = ::loadRepositoryCatalog,
                        onDownloadPackage = ::downloadRepositoryPackage,
                        downloading = repositoryDownloading, downloadProgress = repositoryDownloadPercent,
                        downloadStatus = repositoryDownloadStatus, onCancelDownload = ::cancelRepositoryDownload,
                        onImportLocal = ::choosePatchPackage,
                        localFiles = localDriverFiles,
                        selectedLocalPath = selectedDriverPath,
                        onToggleLocal = ::setLocalDriverEnabled,
                        localMetadata = localDriverMetadata,
                        onRemoveLocal = ::removeLocalDriver,
                        showOnlineRepository = onlineRepositoryOpen,
                        onOpenOnlineRepository = { onlineRepositoryOpen = true; if (repositoryPackages.isEmpty() && !repositoryLoading) loadRepositoryCatalog() }
                    )
                } else {
                    MesaPatcherScreen(
                        sourceName = sourceName,
                        packageDisplayName = packageDisplayName,
                        outputDisplayName = outputDisplayName,
                        outputReady = outputUri != null,
                        inspectionText = inspectionText,
                        statusText = statusText,
                        busy = busy,
                        progressPercent = progressPercent,
                        imageReady = imageReady,
                        packageReady = packageReady,
                        engineReady = engineReady,
                        onChooseSource = ::chooseSource,
                        onChoosePackage = ::choosePatchPackage,
                        onChooseOutput = ::chooseOutput,
                        onOutputSettingsChanged = ::resetOutputSelection,
                        onPatch = ::createOutput,
                        onBrowseRepository = { onlineRepositoryOpen = false; repositoryOpen = true }
                    )
                    }
                }
            }
        }
    }

    private fun loadRepositoryCatalog() {
        if (repositoryLoading) return
        repositoryLoading = true
        repositoryError = null
        Thread {
            try {
                val connection = java.net.URL("https://raw.githubusercontent.com/Anomali1304/mesa-vendor-patcher-rs/main/driver-repository/index.json").openConnection() as java.net.HttpURLConnection
                connection.connectTimeout = 12000
                connection.readTimeout = 12000
                connection.setRequestProperty("Accept", "application/json")
                connection.setRequestProperty("Cache-Control", "no-cache")
                try {
                    if (connection.responseCode !in 200..299) throw IllegalStateException("Repository returned HTTP ${connection.responseCode}.")
                    val root = org.json.JSONObject(connection.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() })
                    if (root.optInt("schema_version", 0) != 1) throw IllegalStateException("Unsupported repository manifest schema.")
                    val entries = root.optJSONArray("packages") ?: org.json.JSONArray()
                    val parsed = buildList {
                        for (index in 0 until entries.length()) {
                            val item = entries.optJSONObject(index) ?: continue
                            val abi = item.optJSONArray("abi") ?: org.json.JSONArray()
                            val targets = item.optJSONArray("targets") ?: org.json.JSONArray()
                            add(MesaDriverPackage(
                                id = item.optString("id"), name = item.optString("name"), version = item.optString("version"),
                                description = item.optString("description"), changelog = item.optString("changelog"),
                                abi = (0 until abi.length()).map { abi.optString(it) }, targets = (0 until targets.length()).map { targets.optString(it) },
                                fileSizeBytes = item.optLong("file_size_bytes"), sha256 = item.optString("sha256"),
                                downloadUrl = item.optString("download_url"), minimumPatcherVersion = item.optString("minimum_patcher_version"),
                                maintainer = item.optString("maintainer"), sourceUrl = item.optString("source_url")
                            ))
                        }
                    }
                    // Resolve the package version and download metadata from the actual latest stable driver release.
                    // The catalog remains the source for descriptive metadata; release data is authoritative for the artifact.
                    val releaseConnection = java.net.URL("https://api.github.com/repos/Anomali1304/mesa-poco-m5/releases/latest").openConnection() as java.net.HttpURLConnection
                    releaseConnection.connectTimeout = 12000
                    releaseConnection.readTimeout = 12000
                    releaseConnection.setRequestProperty("Accept", "application/vnd.github+json")
                    releaseConnection.setRequestProperty("X-GitHub-Api-Version", "2022-11-28")
                    val releaseRoot = try {
                        if (releaseConnection.responseCode !in 200..299) throw IllegalStateException("Driver release lookup returned HTTP ${releaseConnection.responseCode}.")
                        org.json.JSONObject(releaseConnection.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() })
                    } finally { releaseConnection.disconnect() }
                    if (releaseRoot.optBoolean("draft", true) || releaseRoot.optBoolean("prerelease", true)) {
                        throw IllegalStateException("The latest driver release is not a stable published release.")
                    }
                    val releaseTag = releaseRoot.optString("tag_name")
                    val releaseVersion = Regex("(?:^|[-_])v?(\\d+\\.\\d+\\.\\d+)$").find(releaseTag)?.groupValues?.get(1)
                        ?: throw IllegalStateException("Could not determine the driver version from release tag: $releaseTag")
                    val assets = releaseRoot.optJSONArray("assets") ?: org.json.JSONArray()
                    val expectedAssetName = parsed.firstOrNull()?.downloadUrl?.let { runCatching { java.net.URI(it).path.substringAfterLast('/') }.getOrNull() }
                    val releaseAsset = (0 until assets.length()).mapNotNull { assets.optJSONObject(it) }
                        .firstOrNull { asset ->
                            val assetName = asset.optString("name")
                            assetName.endsWith(".zip", ignoreCase = true) &&
                                (expectedAssetName.isNullOrBlank() || assetName == expectedAssetName)
                        } ?: throw IllegalStateException("The latest driver release does not contain the expected universal ZIP asset.")
                    val releaseDigest = releaseAsset.optString("digest").removePrefix("sha256:")
                    if (releaseDigest.isBlank()) throw IllegalStateException("The latest driver release does not provide a SHA-256 digest.")
                    val releaseDownloadUrl = releaseAsset.optString("browser_download_url")
                    if (releaseDownloadUrl.isBlank()) throw IllegalStateException("The latest driver release asset has no download URL.")
                    val releaseSize = releaseAsset.optLong("size", 0L)
                    val synchronizedPackages = parsed.map { item ->
                        item.copy(
                            version = releaseVersion,
                            fileSizeBytes = releaseSize,
                            sha256 = releaseDigest,
                            downloadUrl = releaseDownloadUrl
                        )
                    }
                    runOnUiThread { repositoryPackages = synchronizedPackages; repositoryVersion = root.optString("catalog_version", "—"); repositoryUpdatedAt = root.optString("updated_at", "—") }
                } finally { connection.disconnect() }
            } catch (error: Exception) { runOnUiThread { repositoryError = error.message ?: "Could not load the driver catalog." } }
            finally { runOnUiThread { repositoryLoading = false } }
        }.start()
    }

    private fun downloadRepositoryPackage(item: MesaDriverPackage) {
        if (repositoryDownloading || busy) return
        val parsedUri = runCatching { java.net.URI(item.downloadUrl) }.getOrNull()
        if (parsedUri == null || parsedUri.scheme != "https" ||
            parsedUri.host !in setOf("github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com")) {
            repositoryDownloadStatus = "Only valid HTTPS GitHub release URLs are allowed."
            return
        }
        if (!item.sha256.matches(Regex("[a-fA-F0-9]{64}"))) {
            repositoryDownloadStatus = "Package has no valid SHA-256 checksum."
            return
        }
        repositoryDownloading = true
        repositoryDownloadCancelled = false
        repositoryDownloadPercent = 0
        repositoryDownloadStatus = "Preparing download…"
        Thread {
            val folder = File(filesDir, "driver-packages").apply { mkdirs() }
            val fileName = "${item.id}-${item.version}.zip".replace(Regex("[^A-Za-z0-9._-]"), "_")
            val partial = File(folder, "$fileName.part")
            val target = File(folder, fileName)
            try {
                val connection = java.net.URL(item.downloadUrl).openConnection() as java.net.HttpURLConnection
                repositoryDownloadConnection = connection
                connection.connectTimeout = 15000
                connection.readTimeout = 30000
                connection.instanceFollowRedirects = true
                connection.setRequestProperty("Accept", "application/zip, application/octet-stream")
                connection.connect()
                val finalUri = java.net.URI(connection.url.toString())
                if (finalUri.scheme != "https" || finalUri.host !in setOf("github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"))
                    throw IllegalStateException("Download redirected to an untrusted host.")
                if (connection.responseCode !in 200..299) throw IllegalStateException("Download failed with HTTP ${connection.responseCode}.")
                val expected = connection.contentLengthLong
                if (item.fileSizeBytes > 0 && expected > 0 && expected != item.fileSizeBytes)
                    throw IllegalStateException("Package size does not match the catalog.")
                val digest = java.security.MessageDigest.getInstance("SHA-256")
                var received = 0L
                connection.inputStream.use { input ->
                    FileOutputStream(partial).use { output ->
                        val buffer = ByteArray(262144)
                        while (true) {
                            if (repositoryDownloadCancelled) throw InterruptedException("Download cancelled.")
                            val count = input.read(buffer)
                            if (count < 0) break
                            output.write(buffer, 0, count)
                            digest.update(buffer, 0, count)
                            received += count
                            val progress = if (expected > 0) ((received * 100) / expected).toInt().coerceIn(0, 99) else 0
                            runOnUiThread {
                                repositoryDownloadPercent = progress
                                repositoryDownloadStatus = "Downloaded ${"%.1f".format(received / 1048576.0)} MiB"
                            }
                        }
                        output.fd.sync()
                    }
                }
                if (item.fileSizeBytes > 0 && received != item.fileSizeBytes)
                    throw IllegalStateException("Downloaded file size does not match the catalog.")
                val actual = digest.digest().joinToString("") { "%02x".format(it) }
                if (!actual.equals(item.sha256, ignoreCase = true))
                    throw IllegalStateException("SHA-256 verification failed. Package rejected.")
                if (!partial.renameTo(target)) throw IllegalStateException("Could not finalize downloaded package.")
                runOnUiThread {
                    activateLocalDriver(target)
                    refreshLocalDriverLibrary()
                    repositoryDownloadPercent = 100
                    repositoryDownloadStatus = "SHA-256 verified · added and activated"
                    updateStatus()
                }
            } catch (error: Exception) {
                partial.delete()
                runOnUiThread {
                    repositoryDownloadStatus = if (repositoryDownloadCancelled) "Download cancelled" else (error.message ?: "Download failed")
                }
            } finally {
                repositoryDownloadConnection?.disconnect()
                repositoryDownloadConnection = null
                runOnUiThread { repositoryDownloading = false }
            }
        }.start()
    }

    private fun cancelRepositoryDownload() {
        repositoryDownloadCancelled = true
        repositoryDownloadConnection?.disconnect()
        repositoryDownloadStatus = "Cancelling…"
    }

    private fun refreshLocalDriverLibrary() {
        val prefs = getSharedPreferences("driver_repository", MODE_PRIVATE)
        val folder = File(filesDir, "driver-packages")
        val files = folder.listFiles()?.filter { it.isFile && it.extension.equals("zip", true) }?.sortedByDescending { it.lastModified() } ?: emptyList()
        localDriverFiles = files
        localDriverMetadata = files.mapNotNull { file -> readLocalDriverMetadata(file)?.let { file.absolutePath to it } }.toMap()
        val savedPath = prefs.getString("active_driver_path", null)
        val activeFile = files.firstOrNull { file ->
            runCatching { file.canonicalPath }.getOrNull() == savedPath
        }
        if (activeFile != null) {
            selectedDriverPath = activeFile.canonicalPath
            packageUri = Uri.fromFile(activeFile)
            packageDisplayName = activeFile.name
            packageReady = true
        } else {
            if (savedPath != null) prefs.edit().remove("active_driver_path").apply()
            selectedDriverPath = null
            packageUri = null
            packageDisplayName = "Not selected"
            packageReady = false
        }
        updateStatus()
    }

    private fun readLocalDriverMetadata(file: File): LocalMesaDriverMetadata? {
        fun parseMetadata(bytes: ByteArray, libraryManifestBytes: ByteArray?): LocalMesaDriverMetadata? = runCatching {
            val json = org.json.JSONObject(bytes.toString(Charsets.UTF_8))
            val target = json.optJSONObject("target") ?: org.json.JSONObject()
            val abisJson = json.optJSONArray("abis") ?: org.json.JSONArray()
            val driversJson = json.optJSONArray("drivers") ?: org.json.JSONArray()
            val devicesJson = target.optJSONArray("devices") ?: org.json.JSONArray()
            val buildsValue = json.opt("driver_builds")
            val mesaVersions = when (buildsValue) {
                is org.json.JSONObject -> buildsValue.keys().asSequence()
                    .mapNotNull { key -> buildsValue.optJSONObject(key)?.optString("version")?.takeIf { it.isNotBlank() } }
                    .distinct().toList()
                is org.json.JSONArray -> (0 until buildsValue.length()).mapNotNull { index ->
                    buildsValue.optJSONObject(index)?.optString("version")?.takeIf { it.isNotBlank() }
                }.distinct()
                else -> emptyList()
            }
            val libraryCount = runCatching {
                libraryManifestBytes?.let {
                    org.json.JSONObject(it.toString(Charsets.UTF_8)).optJSONArray("files")?.length()
                } ?: 0
            }.getOrDefault(0)
            LocalMesaDriverMetadata(
                name = json.optString("name", file.nameWithoutExtension).takeIf { it.isNotBlank() } ?: file.nameWithoutExtension,
                packageVersion = json.optString("version", "Unknown").ifBlank { "Unknown" },
                mesaVersion = mesaVersions.joinToString(" / ").ifBlank { "Not specified" },
                description = json.optString("description").takeIf { it.isNotBlank() }
                    ?: "${(0 until driversJson.length()).map { driversJson.optString(it) }.joinToString(" + ").ifBlank { "Mesa graphics drivers" }} for ${target.optString("gpu", "supported GPU")}",
                soc = target.optString("soc", "Not specified"),
                gpu = target.optString("gpu", "Not specified"),
                devices = (0 until devicesJson.length()).map { devicesJson.optString(it) },
                abis = (0 until abisJson.length()).map { abisJson.optString(it) },
                drivers = (0 until driversJson.length()).map { driversJson.optString(it) },
                libraryCount = libraryCount
            )
        }.getOrNull()

        return runCatching {
            ZipFile(file).use { outer ->
                fun parseZipEntries(entries: Sequence<Pair<String, ByteArray>>): LocalMesaDriverMetadata? {
                    val metadata = entries.firstOrNull { it.first.substringAfterLast('/') == "mesa-patch.json" }?.second
                        ?: return null
                    val manifest = entries.firstOrNull { it.first.substringAfterLast('/') == "library-manifest.json" }?.second
                    return parseMetadata(metadata, manifest)
                }
                val outerEntries = outer.entries().asSequence().filter { !it.isDirectory }.map { entry ->
                    entry.name to outer.getInputStream(entry).use { it.readBytes() }
                }.toList()
                parseZipEntries(outerEntries.asSequence())?.let { return@use it }
                val nested = outerEntries.firstOrNull {
                    it.first.substringAfterLast('/').startsWith("mesa-drivers-") &&
                        it.first.endsWith("-android-universal.zip")
                }?.second ?: return@use null
                ZipInputStream(ByteArrayInputStream(nested)).use { inner ->
                    val innerEntries = mutableListOf<Pair<String, ByteArray>>()
                    while (true) {
                        val entry = inner.nextEntry ?: break
                        if (!entry.isDirectory) innerEntries += entry.name to inner.readBytes()
                    }
                    parseZipEntries(innerEntries.asSequence())
                }
            }
        }.getOrNull()
    }

    private fun removeLocalDriver(file: File) {
        val canonicalFolder = File(filesDir, "driver-packages").canonicalFile
        val canonicalFile = runCatching { file.canonicalFile }.getOrNull() ?: return
        if (!canonicalFile.isFile || canonicalFile.parentFile != canonicalFolder) return
        val wasSelected = selectedDriverPath == canonicalFile.absolutePath
        if (!canonicalFile.delete()) return
        if (wasSelected) {
            selectedDriverPath = null
            getSharedPreferences("driver_repository", MODE_PRIVATE).edit().remove("active_driver_path").apply()
            packageUri = null
            packageDisplayName = "Not selected"
            packageReady = false
            updateStatus()
        }
        refreshLocalDriverLibrary()
    }

    private fun activateLocalDriver(file: File) {
        val folder = File(filesDir, "driver-packages").canonicalFile
        val canonicalFile = runCatching { file.canonicalFile }.getOrNull() ?: return
        if (!canonicalFile.isFile || canonicalFile.parentFile != folder ||
            !canonicalFile.extension.equals("zip", ignoreCase = true)) return

        getSharedPreferences("driver_repository", MODE_PRIVATE)
            .edit()
            .putString("active_driver_path", canonicalFile.path)
            .apply()
        selectedDriverPath = canonicalFile.path
        packageUri = Uri.fromFile(canonicalFile)
        packageDisplayName = canonicalFile.name
        packageReady = true
        updateStatus()
    }

    private fun setLocalDriverEnabled(file: File, enabled: Boolean) {
        val folder = File(filesDir, "driver-packages").canonicalFile
        val canonicalFile = runCatching { file.canonicalFile }.getOrNull() ?: return
        if (!canonicalFile.isFile || canonicalFile.parentFile != folder) return

        val prefs = getSharedPreferences("driver_repository", MODE_PRIVATE)
        if (enabled) {
            selectedDriverPath = canonicalFile.path
            packageUri = Uri.fromFile(canonicalFile)
            packageDisplayName = canonicalFile.name
            packageReady = true
            prefs.edit().putString("active_driver_path", canonicalFile.path).apply()
        } else if (selectedDriverPath == canonicalFile.path) {
            selectedDriverPath = null
            packageUri = null
            packageDisplayName = "Not selected"
            packageReady = false
            prefs.edit().remove("active_driver_path").apply()
        }
        updateStatus()
    }

    private fun updateStatus() {
        statusText = when {
            !engineReady -> "The patch engine or device profile isn't available."
            busy -> "Working…"
            imageReady && packageReady && outputUri != null -> "Ready to patch"
            else -> "Choose a vendor image, a driver ZIP, and where to save the patched image."
        }
    }

    private fun chooseSource() {
        if (!engineReady) return
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
            type = "*/*"
        }
        startActivityForResult(intent, REQUEST_SOURCE)
    }

    private fun choosePatchPackage() {
        if (!engineReady) return
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
            type = "application/zip"
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/zip", "application/octet-stream"))
        }
        startActivityForResult(intent, REQUEST_PACKAGE)
    }

    private fun resetOutputSelection() {
        outputUri = null
        outputDisplayName = "Not selected"
        updateStatus()
    }

    private fun chooseOutput(targetFilesystem: String, outputFormat: String) {
        if (!engineReady || busy) return
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
            type = "application/octet-stream"
            putExtra(Intent.EXTRA_TITLE, "vendor_mesa_${targetFilesystem}_${outputFormat}.img")
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.O) {
                putExtra(
                    DocumentsContract.EXTRA_INITIAL_URI,
                    DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:")
                )
            }
        }
        startActivityForResult(intent, REQUEST_OUTPUT)
    }

    private fun createOutput(targetFilesystem: String, outputFormat: String, compression: String, compressionLevel: Int, fixedTimestamp: String) {
        if (!engineReady || busy) return
        val selectedSource = sourceUri ?: return
        val selectedPackage = packageUri ?: return
        val targetUri = outputUri ?: return
        val source = File(cacheDir, "mesa-vendor-source-${System.nanoTime()}.img")
        val output = File(cacheDir, "mesa-vendor-output-${System.nanoTime()}.img")
        val archive = File(cacheDir, "mesa-driver-${System.nanoTime()}.zip")
        val packageRoot = File(cacheDir, "imported-mesa-patch")
        val selectedPackageName = packageDisplayName
        val selectedOutputName = outputDisplayName
        busy = true
        progressPercent = 0
        val processLog = StringBuilder("Mesa Vendor Patcher\n")
        inspectionText = processLog.toString()
        statusText = "Preparing patch…"
        Thread {
            fun log(line: String) {
                runOnUiThread {
                    processLog.append(line).append('\n')
                    inspectionText = processLog.toString()
                    statusText = line
                }
            }
            val result = try {
                log("[1/4] Copying selected vendor image")
                contentResolver.openInputStream(selectedSource)?.use { input ->
                    FileOutputStream(source).use { output -> input.copyTo(output, 1024 * 1024) }
                } ?: throw IllegalStateException("Couldn't open the selected vendor image.")
                log("  - ${source.length()} bytes staged")
                progressPercent = 10
                log("[2/4] Checking selected Mesa package")
                log("  - $selectedPackageName")
                val packageInput = if (selectedPackage.scheme == "file") {
                    selectedPackage.path?.let { File(it) }?.takeIf { it.isFile }?.inputStream()
                } else {
                    contentResolver.openInputStream(selectedPackage)
                }
                packageInput?.use { input ->
                    FileOutputStream(archive).use { output -> input.copyTo(output, 1024 * 1024) }
                } ?: throw IllegalStateException("Couldn't open the selected driver ZIP.")
                packageRoot.deleteRecursively()
                val imported = nativeImportPatch(archive.absolutePath, packageRoot.absolutePath, File(filesDir, "device-profile.json").absolutePath)
                if (!imported.startsWith("Imported")) throw IllegalStateException(imported)
                log("  - ${imported.removePrefix("Imported").trim()}")
                progressPercent = 20
                log("[3/4] Running Mesa Panfrost / PanVK vendor patch pipeline")
                val patched = nativePatchImage(
                        source.absolutePath,
                        output.absolutePath,
                        packageRoot.absolutePath,
                        File(filesDir, "device-profile.json").absolutePath,
                        targetFilesystem,
                        outputFormat,
                        compression,
                        compressionLevel,
                        fixedTimestamp,
                        object : NativeProgressListener {
                            override fun onProgress(message: String) {
                                val cleanMessage = message.trim()
                                progressPercent = when {
                                    cleanMessage.contains("Expanding and validating Android sparse image") -> 24
                                    cleanMessage.contains("Validating source EROFS") || cleanMessage.contains("Validating source EXT4") -> 28
                                    cleanMessage.contains("Reading filesystem tree") -> 38
                                    cleanMessage.contains("Overlaying verified Mesa") -> 50
                                    cleanMessage.contains("Rebuilding EROFS") -> 62
                                     cleanMessage.contains("Encoding Android sparse output") -> 98
                                    cleanMessage.contains("Checking rebuilt filesystem") -> 72
                                    cleanMessage.contains("Verifying Mesa payload") -> 80
                                    cleanMessage.contains("Converting verified Mesa") -> 84
                                    cleanMessage.contains("Calculating expanded filesystem size") -> 87
                                    cleanMessage.contains("Formatting a new EXT4") -> 90
                                    cleanMessage.contains("Copying filesystem tree") -> 93
                                    cleanMessage.contains("Reopening EXT4") -> 96
                                    else -> progressPercent
                                }
                                val logMessage = message.trim().replace(Regex("\\s+"), " ")
                                runOnUiThread {
                                    if (logMessage.isNotEmpty()) processLog.append("  - ").append(logMessage).append('\n')
                                    inspectionText = processLog.toString()
                                    statusText = cleanMessage
                                }
                            }
                        }
                    )
                if (!patched.startsWith("Patched successfully")) {
                    throw IllegalStateException(patched)
                }
                val writtenBytes = Regex("""· (\d+) bytes written""").find(patched)?.groupValues?.get(1)?.toLongOrNull()
                    ?: throw IllegalStateException("Rust did not report the verified output size.")
                progressPercent = 98
                log("[4/4] Writing patched vendor image")
                log("  - $selectedOutputName")
                val totalBytes = output.length()
                contentResolver.openOutputStream(targetUri, "w")?.use { sink ->
                    output.inputStream().use { input ->
                        val buffer = ByteArray(4 * 1024 * 1024)
                        var copied = 0L
                        while (true) {
                            val count = input.read(buffer)
                            if (count < 0) break
                            sink.write(buffer, 0, count)
                            copied += count
                            progressPercent = 98 + if (totalBytes > 0) ((copied * 2) / totalBytes).toInt().coerceIn(0, 2) else 2
                        }
                        sink.flush()
                    }
                } ?: throw IllegalStateException("Couldn't open the output file for writing.")
                progressPercent = 100
                "DONE — ${"%.1f".format(writtenBytes / (1024.0 * 1024.0))} MiB written."
            } catch (error: Exception) {
                "Patch failed: ${error.message ?: error.javaClass.simpleName}"
            } finally {
                source.delete()
                output.delete()
                archive.delete()
                packageRoot.deleteRecursively()
            }
            runOnUiThread {
                busy = false
                if (result.startsWith("DONE")) progressPercent = 100
                processLog.append(result).append('\n')
                inspectionText = processLog.toString()
                statusText = if (result.startsWith("DONE")) "Patch complete" else "Patch failed"
                imageReady = sourceUri != null
                updateStatus()
            }
        }.start()
    }

    private fun displayName(uri: Uri, fallback: String): String {
        val name = contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0)?.takeIf { it.isNotBlank() } else null
        } ?: fallback
        // Display only the selected file name and extension; never expose its folder or storage path.
        return name.substringAfterLast('/').substringAfterLast('\\').ifBlank { fallback }
    }

    @Deprecated("Activity result integration retained for compatibility")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode != RESULT_OK) return
        val resultIntent = data ?: return
        val uri = resultIntent.data ?: return
        when (requestCode) {
            REQUEST_SOURCE -> {
                sourceUri = uri
                runCatching { contentResolver.takePersistableUriPermission(uri, resultIntent.flags and (Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)) }
                sourceName = displayName(uri, "vendor.img")
                imageReady = true
                updateStatus()
            }
            REQUEST_PACKAGE -> {
                runCatching { contentResolver.takePersistableUriPermission(uri, resultIntent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) }
                val importedName = displayName(uri, "mesa-driver.zip")
                if (!importedName.endsWith(".zip", ignoreCase = true)) {
                    statusText = "Only Mesa driver ZIP packages (.zip) are supported."
                    return
                }
                Thread {
                    var temporary: File? = null
                    try {
                        val folder = File(filesDir, "driver-packages").apply { mkdirs() }
                        val safeName = importedName.replace(Regex("[^A-Za-z0-9._-]"), "_")
                        val destination = File(folder, "imported-$safeName")
                        temporary = File(folder, "imported-$safeName.part")
                        contentResolver.openInputStream(uri)?.use { input ->
                            FileOutputStream(temporary).use { output -> input.copyTo(output, 262144) }
                        } ?: throw IllegalStateException("Couldn't read the selected ZIP file.")
                        if (readLocalDriverMetadata(temporary) == null) {
                            throw IllegalStateException("This ZIP isn't a valid Mesa driver package.")
                        }
                        if (destination.exists() && !destination.delete()) {
                            throw IllegalStateException("Couldn't replace the existing imported package.")
                        }
                        if (!temporary.renameTo(destination)) {
                            throw IllegalStateException("Couldn't finalize the imported ZIP package.")
                        }
                        runOnUiThread {
                            activateLocalDriver(destination)
                            refreshLocalDriverLibrary()
                            repositoryDownloadStatus = "ZIP added and activated"
                            updateStatus()
                        }
                    } catch (error: Exception) {
                        temporary?.delete()
                        runOnUiThread { statusText = "Couldn't add ZIP: ${error.message ?: "Couldn't copy the ZIP file."}" }
                    }
                }.start()
            }
            REQUEST_OUTPUT -> {
                outputUri = uri
                runCatching { contentResolver.takePersistableUriPermission(uri, resultIntent.flags and (Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)) }
                outputDisplayName = displayName(uri, "vendor_mesa.img")
                updateStatus()
            }
        }
    }

    private fun copyAsset(assetPath: String, destination: File) {
        destination.parentFile?.mkdirs()
        assets.open(assetPath).use { input -> FileOutputStream(destination).use { output -> input.copyTo(output) } }
    }

    override fun onDestroy() {
        if (isFinishing) {
            File(cacheDir, "imported-mesa-patch").deleteRecursively()
        }
        super.onDestroy()
    }

    companion object {
        private const val REQUEST_SOURCE = 4101
        private const val REQUEST_PACKAGE = 4102
        private const val REQUEST_OUTPUT = 4103
    }
}

@Composable
private fun MesaTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val context = LocalContext.current
    val scheme = if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {
        if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
    } else {
        if (dark) darkColorScheme() else lightColorScheme()
    }
    MaterialTheme(colorScheme = scheme, typography = Typography(), content = content)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MesaPatcherScreen(
    sourceName: String,
    packageDisplayName: String,
    outputDisplayName: String,
    outputReady: Boolean,
    inspectionText: String,
    statusText: String,
    busy: Boolean,
    progressPercent: Int,
    imageReady: Boolean,
    packageReady: Boolean,
    engineReady: Boolean,
    onChooseSource: () -> Unit,
    onChoosePackage: () -> Unit,
    onChooseOutput: (String, String) -> Unit,
    onOutputSettingsChanged: () -> Unit,
    onPatch: (String, String, String, Int, String) -> Unit,
    onBrowseRepository: () -> Unit
) {
    var advancedExpanded by remember { mutableStateOf(false) }
    val advancedProgress by animateFloatAsState(
        targetValue = if (advancedExpanded) 1f else 0f,
        animationSpec = tween(330, easing = FastOutSlowInEasing),
        label = "advancedProgress"
    )
    val advancedPanelVisible = advancedExpanded || advancedProgress > 0f
    val logScrollState = rememberScrollState()
    val logLines = remember(inspectionText) {
        (if (inspectionText.isBlank()) "Patch details will appear here." else inspectionText.trimEnd())
            .lines()
    }
    LaunchedEffect(logLines.size) {
        // Keep the viewport responsive so stage changes do not feel like they pause.
        delay(50)
        logScrollState.animateScrollTo(
            logScrollState.maxValue,
            animationSpec = tween(440, easing = FastOutSlowInEasing)
        )
    }
    var targetFilesystem by remember { mutableStateOf("erofs") }
    var outputFormat by remember { mutableStateOf("sparse") }
    var outputFormatMenu by remember { mutableStateOf(false) }
    var targetMenu by remember { mutableStateOf(false) }
    var compression by remember { mutableStateOf("lz4hc") }
    var compressionMenu by remember { mutableStateOf(false) }
    var level by remember { mutableFloatStateOf(9f) }
    val locked = busy
    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        bottomBar = {}
    ) { padding ->
        Column(
            modifier = Modifier.fillMaxSize().padding(padding).imePadding().padding(horizontal = 16.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Text(
                "Mesa Vendor Patcher",
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.Normal
            )
            Text(
                "Mesa · Panfrost + PanVK",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
            ElevatedCard(shape = RoundedCornerShape(22.dp), modifier = Modifier.fillMaxWidth()) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(13.dp)) {
                    FilePickerRow("Vendor image", "", sourceName, imageReady, onChooseSource, enabled = engineReady && !locked, buttonText = "Browse")
                    FilePickerRow(
                        "Mesa driver ZIP",
                        "",
                        packageDisplayName,
                        packageReady,
                        onBrowseRepository,
                        enabled = engineReady && !locked,
                        buttonText = "Import"
                    )
                    FilePickerRow("Output image", "", outputDisplayName, outputReady, { onChooseOutput(targetFilesystem, outputFormat) }, enabled = engineReady && !locked, buttonText = "Save as")
                }
            }
            TextButton(onClick = { advancedExpanded = !advancedExpanded }, enabled = !locked, contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp)) {
                Icon(if (advancedExpanded) Icons.Outlined.ExpandMore else Icons.Outlined.ChevronRight, contentDescription = null)
                Spacer(Modifier.width(6.dp))
                Text("Advanced options", color = MaterialTheme.colorScheme.onSurface)
            }
            Column(modifier = Modifier.fillMaxWidth().weight(1f)) {
                if (advancedPanelVisible) {
                ElevatedCard(
                    shape = RoundedCornerShape(22.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .layout { measurable, constraints ->
                            // Report a progressively changing height so the Patch button
                            // and log receive their space continuously during collapse.
                            val placeable = measurable.measure(
                                constraints.copy(minHeight = 0, maxHeight = Constraints.Infinity)
                            )
                            val visibleHeight = (placeable.height * advancedProgress)
                                .roundToInt()
                                .coerceIn(0, placeable.height)
                            layout(placeable.width, visibleHeight) {
                                placeable.place(0, 0)
                            }
                        }
                        .animateContentSize(animationSpec = spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow))
                        .clipToBounds()
                        .graphicsLayer { alpha = advancedProgress.coerceIn(0f, 1f) }
                ) {
                        Column(
                            Modifier
                                .padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalArrangement = Arrangement.spacedBy(5.dp)
                        ) {
                            ExposedDropdownMenuBox(
                                expanded = outputFormatMenu,
                                onExpandedChange = { if (!locked) outputFormatMenu = it }
                            ) {
                                OutlinedTextField(
                                    value = outputFormat.uppercase(),
                                    onValueChange = {},
                                    readOnly = true,
                                    enabled = !locked,
                                    label = { Text("Output format") },
                                    trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = outputFormatMenu) },
                                    modifier = Modifier.menuAnchor().fillMaxWidth(),
                                    singleLine = true
                                )
                                ExposedDropdownMenu(
                                    expanded = outputFormatMenu,
                                    onDismissRequest = { outputFormatMenu = false }
                                ) {
                                    DropdownMenuItem(text = { Text("Sparse") }, onClick = { if (outputFormat != "sparse") onOutputSettingsChanged(); outputFormat = "sparse"; outputFormatMenu = false })
                                    DropdownMenuItem(text = { Text("Raw") }, onClick = { if (outputFormat != "raw") onOutputSettingsChanged(); outputFormat = "raw"; outputFormatMenu = false })
                                }
                            }
                            ExposedDropdownMenuBox(
                                expanded = targetMenu,
                                onExpandedChange = { if (!locked) targetMenu = it }
                            ) {
                                OutlinedTextField(
                                    value = targetFilesystem.uppercase(),
                                    onValueChange = {},
                                    readOnly = true,
                                    enabled = !locked,
                                    label = { Text("Output filesystem") },
                                    trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = targetMenu) },
                                    modifier = Modifier.menuAnchor().fillMaxWidth(),
                                    singleLine = true
                                )
                                ExposedDropdownMenu(
                                    expanded = targetMenu,
                                    onDismissRequest = { targetMenu = false }
                                ) {
                                    DropdownMenuItem(text = { Text("EROFS") }, onClick = { targetFilesystem = "erofs"; targetMenu = false })
                                    DropdownMenuItem(text = { Text("EXT4") }, onClick = { targetFilesystem = "ext4"; targetMenu = false })
                                }
                            }
                            AnimatedVisibility(
                                visible = targetFilesystem == "erofs",
                                enter = fadeIn(animationSpec = tween(400, easing = FastOutSlowInEasing)) +
                                    slideInVertically(
                                        initialOffsetY = { height -> (height / 12).coerceAtMost(12) },
                                        animationSpec = tween(460, easing = FastOutSlowInEasing)
                                    ),
                                exit = fadeOut(animationSpec = tween(190, easing = FastOutSlowInEasing)) +
                                    slideOutVertically(
                                        targetOffsetY = { height -> -(height / 14).coerceAtMost(10) },
                                        animationSpec = tween(220, easing = FastOutSlowInEasing)
                                    )
                            ) {
                                Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
                                    ExposedDropdownMenuBox(
                                        expanded = compressionMenu,
                                        onExpandedChange = { if (!locked) compressionMenu = it }
                                    ) {
                                        OutlinedTextField(
                                            value = compression.uppercase(),
                                            onValueChange = {},
                                            readOnly = true,
                                            enabled = !locked,
                                            label = { Text("Compression") },
                                            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = compressionMenu) },
                                            modifier = Modifier.menuAnchor().fillMaxWidth(),
                                            singleLine = true
                                        )
                                        ExposedDropdownMenu(
                                            expanded = compressionMenu,
                                            onDismissRequest = { compressionMenu = false }
                                        ) {
                                            DropdownMenuItem(text = { Text("LZ4") }, onClick = { compression = "lz4"; compressionMenu = false })
                                            DropdownMenuItem(text = { Text("LZ4HC") }, onClick = { compression = "lz4hc"; compressionMenu = false })
                                        }
                                    }
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Text("Compression level", modifier = Modifier.weight(1f))
                                        Text(level.toInt().toString())
                                    }
                                    Slider(value = level, onValueChange = { level = it }, valueRange = 1f..9f, steps = 7, enabled = !locked)
                                }
                            }
                        }
                    }
            }
                Spacer(modifier = Modifier.height(10.dp))
                Column(
                    modifier = Modifier.fillMaxWidth().weight(1f),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                Button(
                    onClick = { onPatch(targetFilesystem, outputFormat, compression, if (compression == "lz4hc") level.toInt() else 0, "") },
                    enabled = engineReady && imageReady && packageReady && outputReady && !locked,
                    modifier = Modifier.fillMaxWidth().height(50.dp),
                    shape = RoundedCornerShape(16.dp)
                ) { Text("Patch", style = MaterialTheme.typography.titleMedium) }
                if (locked) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        LinearProgressIndicator(modifier = Modifier.weight(1f))
                        Text(
                            "$progressPercent%",
                            modifier = Modifier.width(34.dp),
                            textAlign = androidx.compose.ui.text.style.TextAlign.End,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.Medium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                }
                Surface(
                    shape = RoundedCornerShape(18.dp),
                    color = MaterialTheme.colorScheme.surfaceContainer,
                    modifier = Modifier.fillMaxWidth().weight(1f).heightIn(min = 96.dp)
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(14.dp).verticalScroll(logScrollState),
                        verticalArrangement = Arrangement.spacedBy(9.dp)
                    ) {
                        logLines.forEachIndexed { index, rawLine ->
                            key(index) {
                                var rowVisible by remember { mutableStateOf(false) }
                                LaunchedEffect(Unit) { rowVisible = true }
                                AnimatedVisibility(
                                    visible = rowVisible,
                                    enter = fadeIn(animationSpec = tween(260, easing = FastOutSlowInEasing)) +
                                        slideInVertically(
                                            initialOffsetY = { height -> (height / 10).coerceAtMost(8) },
                                            animationSpec = tween(300, easing = FastOutSlowInEasing)
                                        )
                                ) {
                                    val line = rawLine.removePrefix("  - ").trim()
                                    val stage = Regex("""^\[(\d/4)]\s*(.*)$""").find(line)
                                    when {
                                        index == 0 && line == "Mesa Vendor Patcher" -> {
                                            Text(line, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onSurface)
                                        }
                                        stage != null -> {
                                            Row(
                                                modifier = Modifier.fillMaxWidth().padding(top = 3.dp),
                                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                                                verticalAlignment = Alignment.CenterVertically
                                            ) {
                                                Surface(shape = RoundedCornerShape(8.dp), color = MaterialTheme.colorScheme.secondaryContainer) {
                                                    Text(stage.groupValues[1], modifier = Modifier.padding(horizontal = 9.dp, vertical = 5.dp), style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onSecondaryContainer)
                                                }
                                                Text(stage.groupValues[2], modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.onSurface)
                                            }
                                        }
                                        line.startsWith("DONE") -> {
                                            Surface(modifier = Modifier.fillMaxWidth().padding(top = 5.dp), shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.primaryContainer) {
                                                Text(line, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp), style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onPrimaryContainer)
                                            }
                                        }
                                        line.startsWith("Patch failed:") -> {
                                            Surface(modifier = Modifier.fillMaxWidth().padding(top = 5.dp), shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.errorContainer) {
                                                Text(line, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.onErrorContainer)
                                            }
                                        }
                                        line.isNotBlank() -> {
                                            Row(modifier = Modifier.fillMaxWidth().padding(start = 4.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
                                                Surface(modifier = Modifier.padding(top = 7.dp).size(5.dp), shape = RoundedCornerShape(50), color = MaterialTheme.colorScheme.outlineVariant) {}
                                                Text(line, modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, softWrap = true)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MesaRepositoryScreen(
    packages: List<MesaDriverPackage>,
    localFiles: List<File>,
    selectedLocalPath: String?,
    onToggleLocal: (File, Boolean) -> Unit,
    localMetadata: Map<String, LocalMesaDriverMetadata>,
    onRemoveLocal: (File) -> Unit,
    loading: Boolean,
    error: String?,
    catalogVersion: String,
    updatedAt: String,
    onRefresh: () -> Unit,
    onDownloadPackage: (MesaDriverPackage) -> Unit,
    downloading: Boolean,
    downloadProgress: Int,
    downloadStatus: String,
    onCancelDownload: () -> Unit,
    onImportLocal: () -> Unit,
    showOnlineRepository: Boolean,
    onOpenOnlineRepository: () -> Unit
) {
    var query by remember { mutableStateOf("") }
    var selectedPackage by remember { mutableStateOf<MesaDriverPackage?>(null) }
    var removeCandidate by remember { mutableStateOf<File?>(null) }
    val visiblePackages = packages.filter { item ->
        query.isBlank() || item.name.contains(query, ignoreCase = true) ||
            item.version.contains(query, ignoreCase = true) ||
            item.description.contains(query, ignoreCase = true) ||
            item.targets.any { it.contains(query, ignoreCase = true) }
    }
    val visibleLocalFiles = localFiles.filter { query.isBlank() || it.name.contains(query, ignoreCase = true) }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            TopAppBar(
                title = {
                    Text(if (showOnlineRepository) "Driver Repository" else "Drivers", style = MaterialTheme.typography.titleLarge)
                },
                actions = {
                    if (!showOnlineRepository) {
                        IconButton(onClick = onOpenOnlineRepository) {
                            Icon(Icons.Outlined.Inventory2, contentDescription = "Open Repository")
                        }
                    }
                }
            )
        },
        bottomBar = {
            if (!showOnlineRepository) {
                Surface(
                    modifier = Modifier.navigationBarsPadding(),
                    color = MaterialTheme.colorScheme.background,
                    tonalElevation = 2.dp
                ) {
                    FilledTonalButton(
                        onClick = onImportLocal,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
                        shape = RoundedCornerShape(14.dp)
                    ) {
                        Icon(Icons.Outlined.FileOpen, contentDescription = null)
                        Spacer(Modifier.width(8.dp))
                        Text("Import from storage")
                    }
                }
            }
        }
    ) { padding ->
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(padding),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            item(key = "driver-search") {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    placeholder = { Text("Search drivers") },
                    leadingIcon = { Icon(Icons.Outlined.Search, contentDescription = null) },
                    shape = RoundedCornerShape(16.dp)
                )
            }
            if (!showOnlineRepository) {
                item(key = "local-driver-count") {
                    Row(
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 4.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            "${visibleLocalFiles.size} drivers",
                            style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                }
                if (visibleLocalFiles.isEmpty()) {
                    item(key = "local-empty") {
                        Surface(
                            modifier = Modifier.fillMaxWidth(),
                            shape = RoundedCornerShape(20.dp),
                            color = MaterialTheme.colorScheme.surfaceContainer
                        ) {
                            Column(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 28.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(9.dp)
                            ) {
                                Icon(
                                    if (query.isBlank()) Icons.Outlined.FolderOpen else Icons.Outlined.Search,
                                    contentDescription = null,
                                    modifier = Modifier.size(34.dp),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant
                                )
                                Text(
                                    if (query.isBlank()) "No drivers yet" else "No matching drivers",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = MaterialTheme.colorScheme.onSurface
                                )
                                Text(
                                    if (query.isBlank()) "Your imported driver packages will appear here." else "Try a different search term.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    textAlign = androidx.compose.ui.text.style.TextAlign.Center
                                )
                            }
                        }
                    }
                } else {
                    items(visibleLocalFiles, key = { it.absolutePath }) { file ->
                        val canonicalPath = runCatching { file.canonicalPath }.getOrDefault(file.absolutePath)
                        val metadata = localMetadata[file.absolutePath]
                        val driverEnabled = canonicalPath == selectedLocalPath
                        val packageSize = String.format(java.util.Locale.US, "%.1f MiB", file.length() / 1048576.0)
                        val description = metadata?.description?.takeIf { it.isNotBlank() } ?: "Mesa driver package"
                        var expanded by remember(file.absolutePath) { mutableStateOf(false) }

                        Card(
                            onClick = { expanded = !expanded },
                            modifier = Modifier.fillMaxWidth().animateContentSize(animationSpec = spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow)),
                            shape = MaterialTheme.shapes.large,
                            colors = CardDefaults.cardColors(
                                containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                            )
                        ) {
                            Column(
                                modifier = Modifier.padding(start = 16.dp, top = 14.dp, end = 16.dp, bottom = 10.dp)
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(2.dp)
                                    ) {
                                        Text(
                                            text = metadata?.name ?: file.nameWithoutExtension,
                                            style = MaterialTheme.typography.titleMedium,
                                            fontWeight = FontWeight.SemiBold,
                                            lineHeight = MaterialTheme.typography.titleMedium.lineHeight,
                                            maxLines = 2,
                                            overflow = TextOverflow.Ellipsis
                                        )
                                        Text(
                                            text = "Version: ${metadata?.packageVersion ?: "Unknown"}",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant
                                        )
                                        if (metadata?.mesaVersion?.isNotBlank() == true) {
                                            Text(
                                                text = "Mesa: ${metadata.mesaVersion}",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant
                                            )
                                        }
                                    }
                                    Spacer(Modifier.width(12.dp))
                                    Switch(
                                        checked = driverEnabled,
                                        onCheckedChange = { enabled -> onToggleLocal(file, enabled) }
                                    )
                                }

                                Spacer(Modifier.height(8.dp))
                                Text(
                                    text = description,
                                    modifier = Modifier.fillMaxWidth(),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis
                                )

                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Surface(
                                        shape = RoundedCornerShape(50),
                                        color = MaterialTheme.colorScheme.secondaryContainer
                                    ) {
                                        Text(
                                            text = packageSize,
                                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                            style = MaterialTheme.typography.labelMedium,
                                            color = MaterialTheme.colorScheme.onSecondaryContainer
                                        )
                                    }
                                    Spacer(Modifier.weight(1f))
                                    Spacer(Modifier.width(8.dp))
                                }

                                if (expanded) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
                                        horizontalArrangement = Arrangement.End,
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        Surface(
                                            shape = MaterialTheme.shapes.large,
                                            color = MaterialTheme.colorScheme.surfaceContainerHighest
                                        ) {
                                            TextButton(
                                                onClick = { removeCandidate = file },
                                                colors = ButtonDefaults.textButtonColors(
                                                    contentColor = MaterialTheme.colorScheme.error
                                                ),
                                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp)
                                            ) {
                                                Icon(
                                                    Icons.Outlined.DeleteOutline,
                                                    contentDescription = null,
                                                    modifier = Modifier.size(18.dp)
                                                )
                                                Spacer(Modifier.width(8.dp))
                                                Text("Remove", style = MaterialTheme.typography.labelLarge)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                item(key = "online-driver-count") {
                    Row(
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 4.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            if (loading) "Updating list…" else "${visiblePackages.size} drivers",
                            style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                        Spacer(Modifier.weight(1f))
                        TextButton(onClick = onRefresh, enabled = !loading) {
                            Icon(Icons.Outlined.Refresh, contentDescription = null)
                            Spacer(Modifier.width(4.dp))
                            Text("Refresh")
                        }
                    }
                }
                when {
                    loading && packages.isEmpty() -> {
                        item(key = "repository-loading") {
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                                Text("Loading drivers…", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                    error != null && packages.isEmpty() -> {
                        item(key = "repository-error") {
                            Surface(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(18.dp), color = MaterialTheme.colorScheme.errorContainer) {
                                Column(Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text("Unable to load drivers", style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onErrorContainer)
                                    Text(error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onErrorContainer)
                                    TextButton(onClick = onRefresh) { Text("Retry") }
                                }
                            }
                        }
                    }
                    visiblePackages.isEmpty() -> {
                        item(key = "repository-empty") {
                            Surface(modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(18.dp), color = MaterialTheme.colorScheme.surfaceContainer) {
                                Column(modifier = Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                    Text(if (query.isBlank()) "No drivers available" else "No matching drivers", style = MaterialTheme.typography.titleSmall)
                                    Text(
                                        if (query.isBlank()) "No drivers are currently available in the repository." else "Try another search.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                    )
                                }
                            }
                        }
                    }
                    else -> {
                        items(visiblePackages, key = { it.id }) { item ->
                            var expanded by remember(item.id) { mutableStateOf(false) }
                            val packageSize = if (item.fileSizeBytes > 0)
                                String.format(java.util.Locale.US, "%.1f MiB", item.fileSizeBytes / 1048576.0)
                            else "Size unknown"
                            val maintainer = item.maintainer.ifBlank { "Unknown maintainer" }

                            Card(
                                onClick = { expanded = !expanded },
                                modifier = Modifier.fillMaxWidth().animateContentSize(animationSpec = spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow)),
                                shape = MaterialTheme.shapes.large,
                                colors = CardDefaults.cardColors(
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow
                                )
                            ) {                                Column(
                                    modifier = Modifier.padding(start = 16.dp, top = 14.dp, end = 16.dp, bottom = 10.dp)
                                ) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        Column(
                                            modifier = Modifier.weight(1f),
                                            verticalArrangement = Arrangement.spacedBy(2.dp)
                                        ) {
                                            Text(
                                                text = item.name,
                                                style = MaterialTheme.typography.titleMedium,
                                                fontWeight = FontWeight.SemiBold,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis
                                            )
                                            Text(
                                                text = "Version: ${item.version}",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant
                                            )
                                            Text(
                                                text = "By $maintainer",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis
                                            )
                                        }
                                    }

                                    Spacer(Modifier.height(8.dp))
                                    Text(
                                        text = item.description.ifBlank { "Mesa driver package" },
                                        modifier = Modifier.fillMaxWidth(),
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = if (expanded) Int.MAX_VALUE else 2,
                                        overflow = TextOverflow.Ellipsis
                                    )

                                    Row(
                                        modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        Spacer(Modifier.weight(1f))
                                        Text(
                                            text = packageSize,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant
                                        )
                                    }

                                    if (expanded) {
                                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                            Text(
                                                "Panfrost + PanVK",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurface
                                            )
                                            if (item.targets.isNotEmpty()) {
                                                Text(
                                                    "Devices: ${item.targets.joinToString(", ")}",
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                                )
                                            }
                                            if (item.abi.isNotEmpty()) {
                                                Text(
                                                    "ABI: ${item.abi.joinToString(" · ")}",
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                                )
                                            }
                                            Text(
                                                "Required patcher: ${item.minimumPatcherVersion.ifBlank { "Not specified" }}",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant
                                            )
                                            if (item.changelog.isNotBlank()) {
                                                Text(
                                                    "What's included",
                                                    style = MaterialTheme.typography.labelMedium,
                                                    color = MaterialTheme.colorScheme.onSurface
                                                )
                                                Text(
                                                    item.changelog,
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                                )
                                            }
                                        }
                                    }

                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.End,
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        TextButton(onClick = { selectedPackage = item }) {
                                            Text("Details")
                                        }
                                        FilledTonalButton(
                                            onClick = { selectedPackage = item },
                                            enabled = item.downloadUrl.isNotBlank()
                                        ) {
                                            Icon(Icons.Outlined.Download, contentDescription = null)
                                            Spacer(Modifier.width(6.dp))
                                            Text("Download")
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    removeCandidate?.let { file ->
        AlertDialog(
            onDismissRequest = { removeCandidate = null },
            title = { Text("Remove driver?") },
            text = { Text("Are you sure you want to remove this driver from your collection?") },
            confirmButton = {
                TextButton(onClick = { onRemoveLocal(file); removeCandidate = null }) {
                    Text("Remove", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = { TextButton(onClick = { removeCandidate = null }) { Text("Cancel") } }
        )
    }
    selectedPackage?.let { item ->
        AlertDialog(onDismissRequest = { if (!downloading) selectedPackage = null }, title = { Text(item.name) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Version ${item.version}", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
                    Text("ABI: ${item.abi.joinToString().ifBlank { "Not listed" }}", style = MaterialTheme.typography.bodySmall)
                    Text("Required patcher: ${item.minimumPatcherVersion.ifBlank { "Not listed" }}", style = MaterialTheme.typography.bodySmall)
                    Text("Maintainer: ${item.maintainer.ifBlank { "Not listed" }}", style = MaterialTheme.typography.bodySmall)
                    Text("SHA-256: ${item.sha256.ifBlank { "Not available" }}", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (downloadStatus.isNotBlank()) Text(downloadStatus, style = MaterialTheme.typography.bodySmall, color = if (downloadStatus.contains("failed", true) || downloadStatus.contains("rejected", true) || downloadStatus.contains("cancelled", true)) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary)
                    if (downloading) LinearProgressIndicator(progress = { downloadProgress / 100f }, modifier = Modifier.fillMaxWidth())
                    if (downloading) Text("$downloadProgress%", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { selectedPackage = null }, enabled = !downloading) { Text("Close") }
                    Button(onClick = { if (downloading) onCancelDownload() else onDownloadPackage(item) }, enabled = downloading || item.downloadUrl.isNotBlank()) {
                        if (!downloading) {
                            Icon(Icons.Outlined.Download, contentDescription = null)
                            Spacer(Modifier.width(6.dp))
                        }
                        Text(if (downloading) "Cancel download" else "Download")
                    }
                }
            }
        )
    }
}
@Composable
private fun DriverRepositoryLauncher(
    filename: String,
    selected: Boolean,
    enabled: Boolean,
    onOpenRepository: () -> Unit
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Mesa driver ZIP", modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            FilledTonalIconButton(onClick = onOpenRepository, enabled = enabled) {
                Icon(Icons.Outlined.Public, contentDescription = "Open driver library")
            }
        }
        Surface(
            modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp),
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh
        ) {
            Box(Modifier.padding(horizontal = 12.dp, vertical = 12.dp), contentAlignment = Alignment.CenterStart) {
                Text(filename, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis,
                    color = if (selected) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun FilePickerRow(
    title: String,
    subtitle: String,
    filename: String,
    ready: Boolean,
    onClick: () -> Unit,
    enabled: Boolean = true,
    buttonText: String = "Browse",
    busy: Boolean = false
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                if (subtitle.isNotBlank()) Text(subtitle, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Surface(
                modifier = Modifier.weight(1f).heightIn(min = 44.dp),
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh
            ) {
                Box(Modifier.padding(horizontal = 12.dp, vertical = 12.dp), contentAlignment = Alignment.CenterStart) {
                    Text(filename, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurface)
                }
            }
            FilledTonalButton(onClick = onClick, enabled = enabled, shape = RoundedCornerShape(14.dp), modifier = Modifier.height(44.dp)) {
                if (!busy) {
                    val actionIcon = when (buttonText) {
                        "Browse" -> Icons.Outlined.FolderOpen
                        "Import" -> Icons.Outlined.FileOpen
                        "Save as" -> Icons.Outlined.Save
                        else -> Icons.Outlined.FolderOpen
                    }
                    Icon(actionIcon, contentDescription = null)
                    Spacer(Modifier.width(6.dp))
                }
                Text(if (busy) "Importing…" else buttonText)
            }
        }
    }
}