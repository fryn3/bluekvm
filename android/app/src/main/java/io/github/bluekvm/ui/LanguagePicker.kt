package io.github.bluekvm.ui

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import io.github.bluekvm.AppLanguage
import io.github.bluekvm.appLanguages
import io.github.bluekvm.languageFor

@Composable
private fun Flag(language: AppLanguage) {
    val assets = LocalContext.current.assets
    val image = remember(language) {
        assets.open("flags/${language.flag}.png").use { BitmapFactory.decodeStream(it).asImageBitmap() }
    }
    Image(image, contentDescription = null, modifier = Modifier.size(24.dp, 18.dp))
}

@Composable
internal fun LanguagePicker(code: String, onChange: (String) -> Unit) {
    val selected = languageFor(code)
    var open by remember { mutableStateOf(false) }
    Box {
        OutlinedButton(onClick = { open = true }) {
            Flag(selected)
            Spacer(Modifier.width(12.dp))
            Text(selected.label)
            Spacer(Modifier.width(12.dp))
            Text("▾")
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            appLanguages.forEach { language ->
                DropdownMenuItem(
                    text = { Text(language.label) },
                    leadingIcon = { Flag(language) },
                    trailingIcon = { if (language == selected) Text("✓") },
                    onClick = {
                        open = false
                        if (language != selected) onChange(language.code)
                    },
                )
            }
        }
    }
}
