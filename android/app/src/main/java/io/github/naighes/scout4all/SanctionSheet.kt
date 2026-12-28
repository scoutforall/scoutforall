package io.github.naighes.scout4all

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.naighes.scout4all.core.CardEnum
import io.github.naighes.scout4all.core.SanctionTeam
import io.github.naighes.scout4all.core.SanctionPlayerRow
import io.github.naighes.scout4all.core.SanctionedTo
import io.github.naighes.scout4all.core.SendOffKind
import io.github.naighes.scout4all.core.SendOffRow

/** The choice of the lineup row that opens the sanctions. */
@Composable
fun SanctionChoice(onClick: () -> Unit) = Column(
    Modifier.clickable(role = Role.Button, onClick = onClick).padding(horizontal = 4.dp, vertical = 4.dp),
    horizontalAlignment = Alignment.CenterHorizontally,
) {
    Icon(painterResource(R.drawable.ic_card), contentDescription = null, Modifier.size(24.dp))
    Text(stringResource(R.string.sanction), style = MaterialTheme.typography.labelSmall, fontWeight = FontWeight.Bold)
}

/** A card to give: the team, the card with what it does, who got it, then
 * confirm. A player expelled or disqualified who leaves a place takes a
 * second page: who comes in. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SanctionSheet(
    teams: List<SanctionTeam>,
    takes: (SanctionTeam, String) -> SendOffRow,
    onGive: (SanctionTeam, CardEnum, SanctionedTo, String?) -> Unit,
    onDismiss: () -> Unit,
) {
    var sideB by remember { mutableStateOf(teams.first { it.cards.isNotEmpty() }.sideB) }
    var card by remember { mutableStateOf<CardEnum?>(null) }
    var to by remember { mutableStateOf<SanctionedTo>(SanctionedTo.Team) }
    // the second page, and what is chosen on it
    var replacing by remember { mutableStateOf<SendOffRow?>(null) }
    var replacement by remember { mutableStateOf<String?>(null) }
    var noLibero by remember { mutableStateOf(false) }
    val team = teams.firstOrNull { it.sideB == sideB } ?: return
    val other = teams.firstOrNull { it.sideB != sideB } ?: return
    val sendsOff = card == CardEnum.EXPULSION || card == CardEnum.DISQUALIFICATION
    // a player sent off is told, where the team has players
    val told = !sendsOff || team.players.isEmpty() || to != SanctionedTo.Team
    val sentOff = (to as? SanctionedTo.Player)?.let { chosen -> team.players.firstOrNull { it.id == chosen.id } }
    val page = replacing
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded)),
    ) {
        // the choices scroll, the buttons stay in sight
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            Column(
                Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (page != null && sentOff != null) {
                    Text(
                        "${cardName(card!!)} · ${sentOff.number} ${sentOff.name}",
                        style = MaterialTheme.typography.titleLarge,
                    )
                    WhoComesIn(page, other.name, replacement, noLibero) { id ->
                        replacement = id
                        noLibero = id == null
                    }
                } else {
                    Text(stringResource(R.string.sanction), style = MaterialTheme.typography.titleLarge)
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        teams.filter { it.cards.isNotEmpty() }.forEach {
                            FilterChip(
                                selected = it.sideB == sideB,
                                onClick = {
                                    sideB = it.sideB
                                    to = SanctionedTo.Team
                                },
                                label = { Text(it.name) },
                            )
                        }
                    }
                    team.cards.forEach { value -> CardRow(value, card == value, other.name) { card = value } }
                    Text(
                        stringResource(if (sendsOff) R.string.sanction_who_told else R.string.sanction_who),
                        style = MaterialTheme.typography.titleSmall,
                    )
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (!sendsOff || team.players.isEmpty()) {
                            FilterChip(to == SanctionedTo.Team, { to = SanctionedTo.Team }, { Text(stringResource(R.string.sanction_not_told)) })
                        }
                        FilterChip(to == SanctionedTo.Staff, { to = SanctionedTo.Staff }, { Text(stringResource(R.string.staff)) })
                    }
                    listOf(true to R.string.sanction_on_court, false to R.string.sanction_bench).forEach { (onCourt, title) ->
                        val players = team.players.filter { it.onCourt == onCourt }
                        if (players.isNotEmpty()) {
                            Text(
                                stringResource(title),
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                players.forEach { player -> PlayerChip(player, to) { to = it } }
                            }
                        }
                    }
                }
            }
            if (page != null) {
                TextButton(
                    onClick = { replacing = null },
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                ) { Text(stringResource(R.string.back)) }
            }
            val ready = card != null && card in team.cards && told && sentOff?.sentOff == null && when (page?.kind) {
                SendOffKind.SUBSTITUTION, SendOffKind.EXCEPTIONAL -> replacement != null
                SendOffKind.NEW_LIBERO -> replacement != null || noLibero
                else -> true
            }
            // whether the card chosen takes a second page
            val more = if (page == null && sendsOff && sentOff != null && ready) {
                takes(team, sentOff.id).takeIf { it.kind != SendOffKind.NOTHING }
            } else {
                null
            }
            Button(
                onClick = {
                    if (more != null) {
                        replacing = more
                        replacement = null
                        noLibero = false
                    } else {
                        val comesIn = replacement.takeIf { page != null && page.kind != SendOffKind.SECOND_LIBERO }
                        card?.let { onGive(team, it, to, comesIn) }
                    }
                },
                enabled = ready,
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
            ) {
                val label = when {
                    more != null -> R.string.sanction_next
                    page?.kind == SendOffKind.INCOMPLETE -> R.string.sanction_close_set
                    else -> R.string.sanction_give
                }
                Text(stringResource(label))
            }
        }
    }
}

@Composable
private fun cardName(card: CardEnum): String = stringResource(
    when (card) {
        CardEnum.YELLOW -> R.string.yellow_card
        CardEnum.RED -> R.string.red_card
        CardEnum.EXPULSION -> R.string.expulsion
        CardEnum.DISQUALIFICATION -> R.string.disqualification
    },
)

private val YELLOW = Color(0xFFF5C518)
private val RED = Color(0xFFD32F2F)

@Composable
private fun CardShape(color: Color) =
    Box(Modifier.size(width = 16.dp, height = 24.dp).background(color, RoundedCornerShape(3.dp)))

/** A card as the referee shows it, with what it does: yellow and red
 * together in one hand, or apart in two. */
@Composable
private fun CardRow(card: CardEnum, chosen: Boolean, opponent: String, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth()
        .background(
            if (chosen) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainerHighest,
            RoundedCornerShape(12.dp),
        )
        // the chosen one is bordered: the two backgrounds look alike
        .border(2.dp, if (chosen) MaterialTheme.colorScheme.primary else Color.Transparent, RoundedCornerShape(12.dp))
        .selectable(selected = chosen, role = Role.RadioButton, onClick = onClick)
        .padding(12.dp),
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(16.dp),
) {
    Row(Modifier.width(40.dp), horizontalArrangement = Arrangement.Center) {
        when (card) {
            CardEnum.YELLOW -> CardShape(YELLOW)
            CardEnum.RED -> CardShape(RED)
            CardEnum.EXPULSION -> {
                CardShape(YELLOW)
                CardShape(RED)
            }
            CardEnum.DISQUALIFICATION -> {
                CardShape(YELLOW)
                Box(Modifier.width(8.dp))
                CardShape(RED)
            }
        }
    }
    val says = when (card) {
        CardEnum.YELLOW -> stringResource(R.string.yellow_card_says)
        CardEnum.RED -> stringResource(R.string.red_card_says, opponent)
        CardEnum.EXPULSION -> stringResource(R.string.expulsion_says)
        CardEnum.DISQUALIFICATION -> stringResource(R.string.disqualification_says)
    }
    Column {
        Text(cardName(card), style = MaterialTheme.typography.titleMedium)
        Text(says, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** A player to give a card to: one sent off already is greyed, with why. */
@Composable
private fun PlayerChip(player: SanctionPlayerRow, to: SanctionedTo, onChoose: (SanctionedTo) -> Unit) {
    val value = SanctionedTo.Player(player.id)
    val out = player.sentOff?.let { " · ${cardName(it)}" } ?: ""
    FilterChip(to == value, { onChoose(value) }, { Text("${player.number} ${player.name}$out") }, enabled = player.sentOff == null)
}

/** Who takes the place of the player sent off, saying how. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WhoComesIn(
    takes: SendOffRow,
    opponent: String,
    chosen: String?,
    noLibero: Boolean,
    onChoose: (String?) -> Unit,
) {
    val title = when (takes.kind) {
        SendOffKind.SUBSTITUTION -> stringResource(R.string.sanction_substitution)
        SendOffKind.EXCEPTIONAL -> stringResource(R.string.sanction_exceptional)
        SendOffKind.NEW_LIBERO -> stringResource(R.string.sanction_new_libero)
        SendOffKind.SECOND_LIBERO ->
            stringResource(R.string.sanction_second_libero, takes.players.firstOrNull()?.let { "${it.number} ${it.name}" } ?: "")
        // the other team, and the score giving it the set
        SendOffKind.INCOMPLETE -> takes.setEnds?.let {
            stringResource(R.string.sanction_incomplete, opponent, it.winner.toInt(), it.loser.toInt())
        } ?: ""
        SendOffKind.NOTHING -> ""
    }
    Text(title, style = MaterialTheme.typography.titleSmall)
    if (takes.kind == SendOffKind.EXCEPTIONAL) {
        Text(
            stringResource(R.string.sanction_exceptional_says),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    if (takes.kind != SendOffKind.SECOND_LIBERO) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            takes.players.forEach { player ->
                FilterChip(chosen == player.id, { onChoose(player.id) }, { Text("${player.number} ${player.name}") })
            }
            if (takes.kind == SendOffKind.NEW_LIBERO) {
                FilterChip(noLibero, { onChoose(null) }, { Text(stringResource(R.string.sanction_no_libero)) })
            }
        }
    }
}
