package io.github.naighes.scout4all

import androidx.compose.ui.test.onNodeWithTag
import android.graphics.Bitmap
import java.io.ByteArrayOutputStream
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import io.github.naighes.scout4all.core.EvalEnum
import io.github.naighes.scout4all.core.MatchForm
import io.github.naighes.scout4all.core.MatchSide
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A match between two teams, scouted by A: listed by B too, with only its
 * result as B sees it (step 21). */
@RunWith(RobolectricTestRunner::class)
class SeenByBTest {
    @get:Rule val rule = createComposeRule()

    private val italia = saveNationalTeam()
    private val serbia = saveTeam("Serbia")

    /** Italia–Serbia, Italia at home, set 1 won 25–0 by Italia. */
    private val match: String = core { c ->
        c.saveMatch(italia, null, MatchForm("Serbia", "2026-10-25T18:00:00+02:00", true, "6", opponentTeam = serbia))
    }.also { m ->
        startNextSet(italia, m)
        serve(italia, m, *Array(25) { io.github.naighes.scout4all.core.EvalEnum.PERFECT })
    }

    @Test
    fun theMatchIsListedByB() {
        var opened: String? = null
        rule.setContent {
            Scout4AllTheme {
                TeamScreen(serbia, onBack = {}, onEdit = {}, onNewPlayer = {}, onPlayer = {}, onNewMatch = {}, onMatch = { opened = it })
            }
        }
        rule.waitForText(string(R.string.no_players))
        rule.onNode(hasText(string(R.string.matches)) and hasClickAction()).performClick()
        rule.waitForText(string(R.string.scouted_by_opponent))
        rule.onNodeWithText("Italia").assertExists()
        rule.onNodeWithText("Italia").performClick()
        assertEquals(match, opened)
    }

    /** At the head of a match: the logo of the opponent, or the initials of
     * one that is a name only. */
    @Test
    fun theOpponentOfAMatchShowsItsLogoOrItsInitials() {
        val png = Bitmap.createBitmap(8, 8, Bitmap.Config.ARGB_8888).let { bitmap ->
            ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        }
        core { c ->
            c.setTeamLogo(serbia, png)
            c.saveMatch(italia, null, MatchForm("Zeta Volley", "2026-10-18T18:00:00+02:00", true, "6"))
        }
        rule.setContent {
            Scout4AllTheme {
                TeamScreen(italia, onBack = {}, onEdit = {}, onNewPlayer = {}, onPlayer = {}, onNewMatch = {}, onMatch = {})
            }
        }
        rule.waitForText("Italia")
        rule.onNode(hasText(string(R.string.matches)) and hasClickAction()).performClick()
        rule.waitForText("Zeta Volley")
        rule.onNodeWithTag(initialsTag("ZV"), useUnmergedTree = true).assertExists()
        // the only logo: Italia has none
        rule.waitFor {
            listOf(LOGO_AS_IT_IS, LOGO_BACKDROP)
                .sumOf { rule.onAllNodesWithTag(it, useUnmergedTree = true).fetchSemanticsNodes().size } == 1
        }
    }

    @Test
    fun theMatchOfBShowsItsResultAndOpensAsA() {
        var openedAs: String? = null
        rule.setContent {
            Scout4AllTheme {
                MatchScreen(
                    serbia, match, onBack = {}, onEdit = {}, onStartSet = {}, onResumeSet = {}, onSet = {}, onStats = {},
                    onOpenAs = { openedAs = it },
                )
            }
        }
        rule.waitForText(string(R.string.scouted_by_text, "Italia", "Serbia"))
        // the set as B sees it, nothing to change or scout
        rule.onNodeWithText(string(R.string.score_to, 0, 25)).assertExists()
        // no export, edit or delete: not even the menu of them
        rule.onAllNodesWithContentDescription(string(R.string.more_actions)).assertCountEquals(0)
        rule.onNode(hasText(string(R.string.match_stats))).assertDoesNotExist()
        rule.onNode(hasText(string(R.string.open_as_team, "Italia")) and hasClickAction()).performClick()
        assertEquals(italia, openedAs)
    }

    @Test
    fun theMatchOfBOnBothSidesOpensItsStatistics() {
        val (home, m, b) = bothSides()
        var statsOf: String? = null
        rule.setContent {
            Scout4AllTheme {
                MatchScreen(b, m, onBack = {}, onEdit = {}, onStartSet = {}, onResumeSet = {}, onSet = {}, onStats = {}, onStatsOfB = { statsOf = it })
            }
        }
        rule.waitForText(string(R.string.scouted_both_text, "Home", "Visiting"))
        rule.onNode(hasText(string(R.string.match_stats)) and hasClickAction()).performClick()
        assertEquals(home, statsOf)
    }

    /** Italia removed: Serbia sees the result, told why, and may only
     * delete the match. */
    @Test
    fun theMatchOfARemovedAIsOnlyDeleted() {
        core { it.deleteTeam(italia) }
        var deleted = false
        rule.setContent {
            Scout4AllTheme {
                MatchScreen(
                    serbia, match, onBack = {}, onEdit = {}, onStartSet = {}, onResumeSet = {}, onSet = {}, onStats = {},
                    onDeleted = { deleted = true },
                )
            }
        }
        val notice = core { it.matchDetails(serbia, match) }.notice!!
        rule.waitForText(notice)
        rule.onNodeWithText(string(R.string.score_to, 0, 25)).assertExists()
        rule.onNode(hasText(string(R.string.open_as_team, "Italia"))).assertDoesNotExist()
        rule.onAllNodesWithContentDescription(string(R.string.more_actions))[0].performClick()
        rule.waitForText(string(R.string.delete_match))
        rule.onNode(hasText(string(R.string.edit_match))).assertDoesNotExist()
        rule.onNodeWithText(string(R.string.delete_match)).performClick()
        rule.waitForText(string(R.string.delete))
        rule.onNodeWithText(string(R.string.delete)).performClick()
        rule.waitFor { deleted }
        assertEquals(0, core { it.matches(serbia) }.size)
    }

    /** Team B removed, of a match scouted on both sides: why it doesn't go
     * on is told, and only its statistics of A are left. */
    @Test
    fun theMatchOfARemovedBIsTold() {
        val (home, m, b) = bothSides()
        core { it.deleteTeam(b) }
        rule.setContent {
            Scout4AllTheme {
                MatchScreen(home, m, onBack = {}, onEdit = {}, onStartSet = {}, onResumeSet = {}, onSet = {}, onStats = {})
            }
        }
        rule.waitForText(core { it.matchDetails(home, m) }.notice!!)
        rule.onNode(hasText(string(R.string.match_stats)) and hasClickAction()).assertExists()
    }

    /** The set left there by the removal of B is still in progress, not won
     * nor lost. */
    @Test
    fun theSetNobodyCanFinishIsNotOver() {
        val m = startFirstSetBoth(italia, "Livorno")
        serve(italia, m, EvalEnum.PERFECT)
        val b = checkNotNull(core { it.matchForm(italia, m) }.opponentTeam)
        core { it.deleteTeam(b) }
        rule.setContent {
            Scout4AllTheme {
                MatchScreen(italia, m, onBack = {}, onEdit = {}, onStartSet = {}, onResumeSet = {}, onSet = {}, onStats = {})
            }
        }
        rule.waitForText(core { it.matchDetails(italia, m) }.notice!!)
        rule.onNodeWithText(string(R.string.in_progress)).assertExists()
    }

    /** Its form is saved all the same: team B stays the one removed, not
     * another with its name. */
    @Test
    fun theMatchOfARemovedBIsEdited() {
        val (home, m, b) = bothSides()
        core { it.deleteTeam(b) }
        saveTeam("Visiting")
        var saved = false
        rule.setContent { Scout4AllTheme { MatchFormScreen(home, m, onBack = {}, onSaved = { _, _ -> saved = true }) } }
        rule.type(string(R.string.notes), "windy gym")
        rule.goOn()
        rule.save()
        rule.waitFor { saved }
        val form = core { it.matchForm(home, m) }
        assertEquals("windy gym" to b, form.notes to form.opponentTeam)
    }

    /** Removing Italia, its match in progress against Serbia can't be
     * finished by anyone: told before. */
    @Test
    fun theMatchesNobodyCanFinishAreToldBefore() {
        rule.setContent {
            Scout4AllTheme {
                TeamScreen(italia, onBack = {}, onEdit = {}, onNewPlayer = {}, onPlayer = {}, onNewMatch = {}, onMatch = {})
            }
        }
        rule.waitForText("Italia")
        rule.onAllNodesWithContentDescription(string(R.string.more_actions))[0].performClick()
        rule.onNodeWithText(string(R.string.delete_team)).performClick()
        val told = core { it.teamRemoval(italia) }.unfinished!!
        rule.waitFor { rule.onAllNodesWithText(told, substring = true).fetchSemanticsNodes().isNotEmpty() }
    }

    /** The statistics of B, once A is removed. */
    @Test
    fun theStatisticsOfBStayWithoutA() {
        val (home, m, _) = bothSides()
        core { it.deleteTeam(home) }
        rule.setContent { Scout4AllTheme { MatchStatsScreen(home, m, null, MatchSide.B, onBack = {}) } }
        rule.waitForText(string(R.string.stats_summary))
    }

    @Test
    fun theStatisticsOfBAreOfItsSide() {
        val (home, m, _) = bothSides()
        rule.setContent { Scout4AllTheme { MatchStatsScreen(home, m, null, MatchSide.B, onBack = {}) } }
        rule.waitForText(string(R.string.stats_summary))
        rule.onNode(hasText(string(R.string.stats_trend)) and hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)
        rule.waitForIdle()
        // B's color first in the legend of the points
        val legend = rule.onAllNodesWithText("■ ", substring = true, useUnmergedTree = true).fetchSemanticsNodes()
            .map { it.config[SemanticsProperties.Text].joinToString() }
        assertEquals(listOf("■ Visiting", "■ Home"), legend)
    }

    /** The actions of B to watch, like A's (there's no video here: said). */
    @Test
    fun theActionsOfBCanBeWatched() {
        val (home, m, _) = bothSides()
        var watched: VideoRequest.Clips? = null
        rule.setContent { Scout4AllTheme { MatchStatsScreen(home, m, null, MatchSide.B, onBack = {}) { watched = it } } }
        rule.waitForText(string(R.string.stats_summary))
        rule.onNode(hasText(string(R.string.stats_detail)) and hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)
        rule.waitForText(string(R.string.clips_no_video))
        assertEquals(null, watched)
    }
}
