package dev.oxide.browser.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay

/** Klickfläche, die beim Drücken federnd nachgibt und kurz vibriert. */
fun Modifier.press(enabled: Boolean = true, scaleTo: Float = .93f, onClick: () -> Unit): Modifier = composed {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val scale by animateFloatAsState(if (pressed) scaleTo else 1f, bouncy(), label = "press")
    val haptic = LocalHapticFeedback.current
    graphicsLayer { scaleX = scale; scaleY = scale }.clickable(source, null, enabled, role = Role.Button) {
        haptic.performHapticFeedback(HapticFeedbackType.ContextClick)
        onClick()
    }
}

/** Gestaffeltes Einfliegen in Listen. */
fun Modifier.enter(index: Int): Modifier = composed {
    val t = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        delay(index.coerceAtMost(12) * 22L)
        t.animateTo(1f, bouncy())
    }
    graphicsLayer {
        alpha = t.value.coerceIn(0f, 1f)
        translationY = (1 - t.value) * 28.dp.toPx()
        val s = .94f + .06f * t.value
        scaleX = s
        scaleY = s
    }
}

private fun hue(s: String) = (s.fold(7) { a, c -> a * 31 + c.code } and 0x7fffffff) % 360

fun tint(name: String): Brush {
    val h = hue(name).toFloat()
    return Brush.linearGradient(listOf(Color.hsl(h, .78f, .62f), Color.hsl((h + 45) % 360, .72f, .46f)))
}

@Composable
fun Avatar(name: String, size: Dp, radius: Dp, modifier: Modifier = Modifier) {
    Box(modifier.size(size).clip(RoundedCornerShape(radius)).background(tint(name)), Alignment.Center) {
        Text((name.firstOrNull() ?: '?').uppercase(), color = Color.White, fontWeight = FontWeight.Bold, fontSize = (size.value * .42f).sp)
    }
}

@Composable
fun RoundButton(icon: Ic, label: String, modifier: Modifier = Modifier, size: Dp = 44.dp, tint: Color? = null, enabled: Boolean = true, onClick: () -> Unit) {
    val p = LocalPalette.current
    Box(modifier.size(size).alpha(if (enabled) 1f else .3f).press(enabled, .8f, onClick).clip(CircleShape), Alignment.Center) {
        Glyph(icon, label, tint = tint ?: p.fg)
    }
}

@Composable
fun GlassButton(text: String, modifier: Modifier = Modifier, primary: Boolean = false, danger: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val p = LocalPalette.current
    val shape = RoundedCornerShape(16.dp)
    val body = if (primary) Modifier.clip(shape).background(HotBrush) else Modifier.pane(16.dp)
    Box(modifier.heightIn(min = 44.dp).alpha(if (enabled) 1f else .5f).press(enabled, onClick = onClick).then(body).padding(horizontal = 18.dp, vertical = 11.dp), Alignment.Center) {
        Text(text, color = if (primary) Color.White else if (danger) p.bad else p.fg, fontWeight = FontWeight.SemiBold, maxLines = 1)
    }
}

/** Fragt vor dem Ausführen durch einen zweiten Druck nach. */
@Composable
fun ConfirmButton(text: String, modifier: Modifier = Modifier, action: () -> Unit) {
    var armed by remember { mutableStateOf(false) }
    LaunchedEffect(armed) { if (armed) { delay(3000); armed = false } }
    GlassButton(if (armed) "Wirklich?" else text, modifier, danger = true) { if (armed) { armed = false; action() } else armed = true }
}

@Composable
fun Item(title: String, subtitle: String?, lead: @Composable () -> Unit, modifier: Modifier = Modifier, onClick: (() -> Unit)? = null, trail: @Composable RowScope.() -> Unit = {}) {
    val p = LocalPalette.current
    val click = if (onClick != null) Modifier.press(scaleTo = .97f, onClick = onClick) else Modifier
    Row(modifier.fillMaxWidth().then(click).padding(horizontal = 6.dp, vertical = 8.dp), Arrangement.spacedBy(13.dp), Alignment.CenterVertically) {
        lead()
        Column(Modifier.weight(1f)) {
            Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.Medium)
            if (subtitle != null) Text(subtitle, color = p.dim, fontSize = 12.5.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, lineHeight = 16.sp)
        }
        trail()
    }
}

@Composable
fun IconLead(icon: Ic) = Box(Modifier.size(40.dp).pane(14.dp), Alignment.Center) { Glyph(icon, null, size = 20.dp) }

@Composable
fun Label(text: String) = Text(text, Modifier.padding(start = 6.dp, top = 14.dp, bottom = 4.dp), color = LocalPalette.current.dim, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold)

@Composable
fun Field(
    value: String, onChange: (String) -> Unit, hint: String, modifier: Modifier = Modifier, icon: Ic? = null, secret: Boolean = false,
    keyboard: KeyboardOptions = KeyboardOptions.Default, onDone: (() -> Unit)? = null, trail: @Composable RowScope.() -> Unit = {},
) {
    val p = LocalPalette.current
    var shown by remember { mutableStateOf(false) }
    val options = if (secret) keyboard.copy(keyboardType = KeyboardType.Password, autoCorrectEnabled = false) else keyboard
    Row(modifier.fillMaxWidth().height(52.dp).pane(18.dp).padding(start = 16.dp, end = 4.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        if (icon != null) Glyph(icon, null, tint = p.dim, size = 20.dp)
        Box(Modifier.weight(1f)) {
            if (value.isEmpty()) Text(hint, color = p.faint, maxLines = 1)
            BasicTextField(
                value, onChange, Modifier.fillMaxWidth(), singleLine = true, textStyle = TextStyle(color = p.fg, fontSize = 16.sp), cursorBrush = SolidColor(Hot[0]),
                keyboardOptions = options, keyboardActions = KeyboardActions { onDone?.invoke() },
                visualTransformation = if (secret && !shown) PasswordVisualTransformation() else VisualTransformation.None,
            )
        }
        trail()
        if (secret) RoundButton(Ic.Eye, if (shown) "Verbergen" else "Anzeigen", tint = if (shown) Hot[0] else p.dim) { shown = !shown }
    }
}

@Composable
fun Toggle(on: Boolean, onChange: (Boolean) -> Unit) {
    val p = LocalPalette.current
    val x by animateDpAsState(if (on) 23.dp else 3.dp, bouncy(), label = "knob")
    val color by animateColorAsState(if (on) p.good else p.fill, label = "track")
    Box(Modifier.press(scaleTo = .92f) { onChange(!on) }.size(52.dp, 32.dp).clip(CircleShape).background(color)) {
        Box(Modifier.offset(x = x, y = 3.dp).size(26.dp).clip(CircleShape).background(Color.White))
    }
}

@Composable
fun Meter(score: Int) {
    val p = LocalPalette.current
    val part by animateFloatAsState((score + 1) / 5f, bouncy(), label = "meter")
    val color by animateColorAsState(listOf(p.bad, p.bad, Color(0xFFFFB14E), Color(0xFFB5E34F), p.good).getOrElse(score) { p.fill }, label = "meter")
    Box(Modifier.fillMaxWidth().height(6.dp).clip(CircleShape).background(p.fill)) {
        Box(Modifier.fillMaxWidth(part.coerceIn(0f, 1f)).height(6.dp).clip(CircleShape).background(color))
    }
}

@Composable
fun Empty(icon: Ic, text: String) = Column(Modifier.fillMaxWidth().padding(36.dp), Arrangement.spacedBy(14.dp), Alignment.CenterHorizontally) {
    val p = LocalPalette.current
    Glyph(icon, null, size = 46.dp, tint = p.faint)
    Text(text, color = p.dim, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
}

@Composable
fun Appear(visible: Boolean, content: @Composable () -> Unit) = AnimatedVisibility(
    visible, enter = androidx.compose.animation.scaleIn(bouncy(), .85f) + androidx.compose.animation.fadeIn(),
    exit = androidx.compose.animation.scaleOut(targetScale = .9f) + androidx.compose.animation.fadeOut(),
) { content() }
