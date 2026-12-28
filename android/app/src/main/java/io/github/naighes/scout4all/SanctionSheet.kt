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
import io.github.naighes.scout4all.core.SanctionedTo

/** The choice of the lineup row that opens the sanctions. */
@Composable
fun SanctionChoice(onClick: () -> Unit) = Column(
    Modifier.clickable(role = Role.Button, onClick = onClick).padding(horizontal = 4.dp, vertical = 4.dp),
    horizontalAlignment = Alignment.CenterHorizontally,
) {
    Icon(painterResource(R.drawable.ic_card), contentDescription = null, Modifier.size(24.dp))
    Text(stringResource(R.string.sanction), style = MaterialTheme.typography.labelSmall, fontWeight = FontWeight.Bold)
}

/** A card to give: the team, the card with what it does, who got it (not
 * needed), then confirm. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SanctionSheet(
    teams: List<SanctionTeam>,
    onGive: (SanctionTeam, CardEnum, SanctionedTo) -> Unit,
    onDismiss: () -> Unit,
) {
    var sideB by remember { mutableStateOf(teams.first { it.cards.isNotEmpty() }.sideB) }
    var card by remember { mutableStateOf<CardEnum?>(null) }
    var to by remember { mutableStateOf<SanctionedTo>(SanctionedTo.Team) }
    val team = teams.firstOrNull { it.sideB == sideB } ?: return
    val other = teams.firstOrNull { it.sideB != sideB } ?: return
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, enabledValues = setOf(SheetValue.Hidden, SheetValue.Expanded)),
    ) {
        // the players scroll, the button stays in sight
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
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
            team.cards.forEach { value ->
                val (name, says) = when (value) {
                    CardEnum.RED -> stringResource(R.string.red_card) to stringResource(R.string.red_card_says, other.name)
                    else -> stringResource(R.string.yellow_card) to stringResource(R.string.yellow_card_says)
                }
                val chosen = card == value
                Row(
                    Modifier.fillMaxWidth()
                        .background(
                            if (chosen) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainerHighest,
                            RoundedCornerShape(12.dp),
                        )
                        // the chosen one is bordered: the two backgrounds look alike
                        .border(2.dp, if (chosen) MaterialTheme.colorScheme.primary else Color.Transparent, RoundedCornerShape(12.dp))
                        .selectable(selected = chosen, role = Role.RadioButton) { card = value }
                        .padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    Box(
                        Modifier.size(width = 20.dp, height = 28.dp).background(
                            if (value == CardEnum.RED) Color(0xFFD32F2F) else Color(0xFFF5C518),
                            RoundedCornerShape(3.dp),
                        ),
                    )
                    Column {
                        Text(name.replaceFirstChar { it.uppercase() }, style = MaterialTheme.typography.titleMedium)
                        Text(says, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            Text(stringResource(R.string.sanction_who), style = MaterialTheme.typography.titleSmall)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(to == SanctionedTo.Team, { to = SanctionedTo.Team }, { Text(stringResource(R.string.sanction_not_told)) })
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
                        players.forEach { player ->
                            val value = SanctionedTo.Player(player.id)
                            FilterChip(to == value, { to = value }, { Text("${player.number} ${player.name}") })
                        }
                    }
                }
            }
        }
            Button(
                onClick = { card?.let { onGive(team, it, to) } },
                enabled = card != null && card in team.cards,
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
            ) { Text(stringResource(R.string.sanction_give)) }
        }
    }
}
