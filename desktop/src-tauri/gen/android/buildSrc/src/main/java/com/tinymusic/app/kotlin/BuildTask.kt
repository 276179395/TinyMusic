import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import org.apache.tools.ant.taskdefs.condition.Os
import org.gradle.api.DefaultTask
import org.gradle.api.GradleException
import org.gradle.api.logging.LogLevel
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.TaskAction
import javax.inject.Inject
import org.gradle.process.ExecOperations

abstract class BuildTask : DefaultTask() {
    @get:Inject
    abstract val execOperations: ExecOperations

    @Input
    var rootDirRel: String? = null
    @Input
    var projectDir: String? = null
    @Input
    var target: String? = null
    @Input
    var release: Boolean? = null

    @TaskAction
    fun assemble() {
        val executable = """pnpm""";
        try {
            runTauriCli(executable)
        } catch (e: Exception) {
            if (copyLibraryAfterWindowsSymlinkFailure(e)) {
                return
            }
            if (Os.isFamily(Os.FAMILY_WINDOWS)) {
                // Try different Windows-specific extensions
                val fallbacks = listOf(
                    "$executable.exe",
                    "$executable.cmd",
                    "$executable.bat",
                )

                var lastException: Exception = e
                for (fallback in fallbacks) {
                    try {
                        runTauriCli(fallback)
                        return
                    } catch (fallbackException: Exception) {
                        if (copyLibraryAfterWindowsSymlinkFailure(fallbackException)) {
                            return
                        }
                        lastException = fallbackException
                    }
                }
                throw lastException
            } else {
                throw e;
            }
        }
    }

    fun copyLibraryAfterWindowsSymlinkFailure(error: Exception): Boolean {
        if (
            !Os.isFamily(Os.FAMILY_WINDOWS) ||
            !error.message.orEmpty().contains("Creation symbolic link is not allowed")
        ) {
            return false
        }

        val rootDirRel = rootDirRel ?: return false
        val projectDir = projectDir ?: return false
        val target = target ?: return false
        val release = release ?: return false
        val targetTriple = when (target) {
            "aarch64" -> "aarch64-linux-android"
            "armv7" -> "armv7-linux-androideabi"
            "i686" -> "i686-linux-android"
            "x86_64" -> "x86_64-linux-android"
            else -> return false
        }
        val targetAbi = when (target) {
            "aarch64" -> "arm64-v8a"
            "armv7" -> "armeabi-v7a"
            "i686" -> "x86"
            "x86_64" -> "x86_64"
            else -> return false
        }
        val profile = if (release) "release" else "debug"
        val rootDir = File(projectDir, rootDirRel)
        val source = File(rootDir, "target/$targetTriple/$profile/libtinymusic_shell.so")
        if (!source.isFile) {
            return false
        }

        val destination = File(projectDir, "src/main/jniLibs/$targetAbi/${source.name}")
        Files.createDirectories(destination.parentFile.toPath())
        Files.copy(source.toPath(), destination.toPath(), StandardCopyOption.REPLACE_EXISTING)
        return true
    }

    fun runTauriCli(executable: String) {
        val rootDirRel = rootDirRel ?: throw GradleException("rootDirRel cannot be null")
        val target = target ?: throw GradleException("target cannot be null")
        val release = release ?: throw GradleException("release cannot be null")
        val args = listOf("tauri", "android", "android-studio-script");
        val capturedOutput = ByteArrayOutputStream()
        val capturedError = ByteArrayOutputStream()

        try {
            execOperations.exec {
                workingDir(File(projectDir, rootDirRel))
                executable(executable)
                args(args)
                standardOutput = capturedOutput
                errorOutput = capturedError
                if (logger.isEnabled(LogLevel.DEBUG)) {
                    args("-vv")
                } else if (logger.isEnabled(LogLevel.INFO)) {
                    args("-v")
                }
                if (release) {
                    args("--release")
                }
                args(listOf("--target", target))
            }.assertNormalExitValue()
        } catch (error: Exception) {
            val output = capturedOutput.toString(Charsets.UTF_8) +
                capturedError.toString(Charsets.UTF_8)
            if (output.isNotBlank()) {
                logger.error(output)
            }
            throw GradleException("${error.message.orEmpty()}\n$output", error)
        }

        val output = capturedOutput.toString(Charsets.UTF_8) +
            capturedError.toString(Charsets.UTF_8)
        if (output.isNotBlank()) {
            logger.lifecycle(output)
        }
    }
}
