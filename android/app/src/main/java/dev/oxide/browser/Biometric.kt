package dev.oxide.browser

import android.app.Activity
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import kotlinx.coroutines.suspendCancellableCoroutine
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.coroutines.resume

/**
 * Entsperren per Fingerabdruck oder Gesicht. Der Tresorschlüssel wird mit einem Schlüssel aus dem
 * Android Keystore verschlüsselt, den die Hardware erst nach einer starken biometrischen Prüfung
 * benutzt und der verfällt, sobald neue Biometrie eingerichtet wird.
 */
object Biometric {
    private const val ALIAS = "vault"
    private const val CIPHER = "AES/GCM/NoPadding"
    private val store get() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    fun available(activity: Activity): Boolean {
        val manager = activity.getSystemService(BiometricManager::class.java) ?: return false
        val state = if (Build.VERSION.SDK_INT >= 30) manager.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        else @Suppress("DEPRECATION") manager.canAuthenticate()
        return state == BiometricManager.BIOMETRIC_SUCCESS
    }

    private fun createKey(): SecretKey {
        val spec = { strongBox: Boolean ->
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setUserAuthenticationRequired(true)
                .setInvalidatedByBiometricEnrollment(true)
                .setIsStrongBoxBacked(strongBox)
                // Jede einzelne Benutzung verlangt eine starke Biometrie, die Gerätesperre genügt nicht.
                .apply { if (Build.VERSION.SDK_INT >= 30) setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG) }
                .build()
        }
        fun make(strongBox: Boolean) = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run { init(spec(strongBox)); generateKey() }
        return runCatching { make(true) }.getOrElse { make(false) }
    }

    /** Verpackt den Schlüssel des offenen Tresors. Ergebnis: `iv:geheimtext` oder `null` bei Abbruch. */
    suspend fun wrap(activity: Activity, key: String): String? {
        val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.ENCRYPT_MODE, createKey()) }
        val ready = prompt(activity, cipher, "Schnelles Entsperren einrichten") ?: return null
        val sealed = ready.doFinal(key.toByteArray())
        return encode(ready.iv) + ":" + encode(sealed)
    }

    /** Wirft, wenn der Schlüssel nicht mehr gültig ist; `null` bei Abbruch. */
    suspend fun unwrap(activity: Activity, wrapped: String): String? {
        val (iv, sealed) = wrapped.split(":").map { Base64.decode(it, Base64.NO_WRAP) }
        val key = store.getKey(ALIAS, null) as SecretKey
        val cipher = Cipher.getInstance(CIPHER).apply { init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv)) }
        return prompt(activity, cipher, "Tresor entsperren")?.doFinal(sealed)?.decodeToString()
    }

    fun forget() {
        runCatching { store.deleteEntry(ALIAS) }
    }

    private fun encode(b: ByteArray) = Base64.encodeToString(b, Base64.NO_WRAP)

    private suspend fun prompt(activity: Activity, cipher: Cipher, title: String): Cipher? = suspendCancellableCoroutine { done ->
        val cancel = CancellationSignal()
        done.invokeOnCancellation { cancel.cancel() }
        val executor = activity.mainExecutor
        val finish = { c: Cipher? -> if (done.isActive) done.resume(c) }
        val builder = BiometricPrompt.Builder(activity).setTitle(title).setNegativeButton("Abbrechen", executor) { _, _ -> finish(null) }
        if (Build.VERSION.SDK_INT >= 30) builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        builder.build().authenticate(
            BiometricPrompt.CryptoObject(cipher), cancel, executor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = finish(result.cryptoObject?.cipher)
                override fun onAuthenticationError(code: Int, message: CharSequence?) = finish(null)
            },
        )
    }
}
