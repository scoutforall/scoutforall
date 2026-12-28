package io.github.naighes.scout4all

import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertIsNotEnabled
import org.junit.Assert.assertTrue
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import io.github.naighes.scout4all.core.EvalEnum
import io.github.naighes.scout4all.core.RoleEnum
import io.github.naighes.scout4all.core.PlayerForm
import io.github.naighes.scout4all.core.EventTypeEnum
import io.github.naighes.scout4all.core.Scouting
import io.github.naighes.scout4all.core.ScoutingState
import io.github.naighes.scout4all.core.TeamSideEnum
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Scouting a set, as the scout touches it; the core saves each event. */
@RunWith(RobolectricTestRunner::class)
class ScoutingTest {
    @get:Rule val rule = createComposeRule()

    private val team = saveNationalTeam()
    private val match = startFirstSet(team)
    private var back = 0

    private fun show() {
        rule.setContent { Scout4AllTheme { ScoutingScreen(team, match, onBack = { back++ }) } }
        rule.waitForText("Cortona", substring = true)
    }

    /** What the core saved, read again as when the set is resumed. */
    private fun saved(): ScoutingState = core { it.scouting(team, match) }.state()

    private fun score(state: ScoutingState) = state.scoreUs.toInt() to state.scoreThem.toInt()

    private fun touch(text: String) {
        // the points without a cause say "+1" and their team for TalkBack only
        val touchable = (if (text.startsWith("+1 ")) hasContentDescription(text) else hasText(text)) and hasClickAction() and isEnabled()
        rule.waitFor { rule.onAllNodes(touchable).fetchSemanticsNodes().size == 1 }
        rule.onNode(touchable).performClick()
    }

    private fun hasStateDescription(state: String) =
        SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, state)

    private fun undo() {
        rule.onNode(hasContentDescription(string(R.string.undo)) and hasClickAction()).performClick()
    }

    @Test
    fun theChoicesMeasuredForTheHeightAreNotThere() {
        show()
        // not even for TalkBack
        assertEquals(1, rule.onAllNodes(hasText("#") and hasClickAction()).fetchSemanticsNodes().size)
    }

    @Test
    fun aRedCardGivesTheOpponentThePoint() {
        show()
        rule.onNode(hasContentDescription(string(R.string.lineup)) and hasClickAction()).performClick()
        touch(string(R.string.sanction))
        rule.waitForText(string(R.string.sanction_who))
        rule.onNode(hasText(string(R.string.red_card), ignoreCase = true) and hasClickAction()).performClick()
        rule.onNode(hasText(string(R.string.staff)) and hasClickAction()).performScrollTo().performClick()
        rule.onNode(hasText(string(R.string.sanction_give)) and hasClickAction()).performClick()
        rule.waitFor { score(saved()) == 0 to 1 }
    }

    @Test
    fun anExpelledPlayerIsReplaced() {
        // a team with somebody on the bench
        val team = saveNationalTeam()
        core { it.savePlayer(team, null, PlayerForm("Stella Nervini", RoleEnum.OUTSIDE_HITTER, "16")) }
        val match = startFirstSet(team)
        rule.setContent { Scout4AllTheme { ScoutingScreen(team, match, onBack = {}) } }
        rule.waitForText("Cortona", substring = true)
        val saved = { core { it.scouting(team, match) }.state() }
        val scouting = core { it.scouting(team, match) }
        val expelled = scouting.sanctionTeams()[0].players.first { it.onCourt && it.number.toInt() != 6 }
        val comesIn = scouting.sendOff(false, expelled.id).players.first()
        rule.onNode(hasContentDescription(string(R.string.lineup)) and hasClickAction()).performClick()
        touch(string(R.string.sanction))
        rule.waitForText(string(R.string.sanction_who))
        rule.onNode(hasText(string(R.string.expulsion)) and hasClickAction()).performScrollTo().performClick()
        rule.onNode(hasText("${expelled.number} ${expelled.name}") and hasClickAction()).performScrollTo().performClick()
        rule.onNode(hasText(string(R.string.sanction_next)) and hasClickAction()).performClick()
        rule.waitForText(string(R.string.sanction_substitution))
        rule.onNode(hasText("${comesIn.number} ${comesIn.name}") and hasClickAction()).performScrollTo().performClick()
        rule.onNode(hasText(string(R.string.sanction_give)) and hasClickAction()).performClick()
        rule.waitFor { saved().events.size == 1 }
        assertEquals(0 to 0, score(saved()))
    }

    @Test
    fun aTeamWithNobodyToComeInLosesTheSet() {
        // nobody on the bench
        show()
        val scouting = core { it.scouting(team, match) }
        val expelled = scouting.sanctionTeams()[0].players.first { it.onCourt && it.number.toInt() != 6 }
        rule.onNode(hasContentDescription(string(R.string.lineup)) and hasClickAction()).performClick()
        touch(string(R.string.sanction))
        rule.waitForText(string(R.string.sanction_who))
        rule.onNode(hasText(string(R.string.expulsion)) and hasClickAction()).performScrollTo().performClick()
        rule.onNode(hasText("${expelled.number} ${expelled.name}") and hasClickAction()).performScrollTo().performClick()
        rule.onNode(hasText(string(R.string.sanction_next)) and hasClickAction()).performClick()
        rule.waitForText("25-0", substring = true)
        rule.onNode(hasText(string(R.string.sanction_close_set)) and hasClickAction()).performClick()
        rule.waitForText(string(R.string.set_lost, 1))
        rule.waitForText(string(R.string.score_to, 0, 25), substring = true)
    }

    @Test
    fun anAceIsOurPoint() {
        show()
        touch("#")
        rule.waitFor { score(saved()) == 1 to 0 }
        rule.waitForText("serve #", substring = true)
    }

    /** Where our serve went, touched on the court while it waits for its
     * evaluation: a cell, then the one next to it along with it (two cells
     * of 1 and 9: on the line between them), saved with it; touched again,
     * taken back; never required. */
    @Test
    fun theServeZoneIsTouchedOnTheCourt() {
        show()
        val zone = { label: String -> hasContentDescription("${string(R.string.serve_zone)} $label") and hasClickAction() }
        val chosen = { rule.onAllNodes(hasStateDescription(string(R.string.zone_chosen))).fetchSemanticsNodes().size }
        rule.waitFor { rule.onAllNodes(zone("1B")).fetchSemanticsNodes().size == 1 }
        // chosen, taken back
        rule.onNode(zone("1B")).performClick()
        rule.waitFor { rule.onAllNodes(zone("1B") and hasStateDescription(string(R.string.zone_chosen))).fetchSemanticsNodes().size == 1 }
        rule.onNode(zone("1B")).performClick()
        rule.waitFor { chosen() == 0 }
        // 1B, then 9A under it: both chosen, told under the score; one
        // behind the other, no conflict zone
        rule.onNode(zone("1B")).performClick()
        rule.onNode(zone("9A")).performClick()
        rule.waitFor { chosen() == 2 }
        rule.waitForText("1B-9A", substring = true)
        assertTrue(rule.onAllNodes(hasText("(1/9)", substring = true)).fetchSemanticsNodes().isEmpty())
        touch("#")
        rule.waitFor { saved().events.size == 1 }
        assertEquals("1B-9A", saved().events[0].target)
        // the next serve, without one
        rule.waitFor { rule.onAllNodes(hasStateDescription(string(R.string.zone_chosen))).fetchSemanticsNodes().isEmpty() }
        touch("=")
        rule.waitFor { saved().events.size == 2 }
        // the last first
        assertEquals(listOf(null, "1B-9A"), saved().events.map { it.target })
        // their serve: the players again, no zones
        rule.waitFor { rule.onAllNodes(zone("8A")).fetchSemanticsNodes().isEmpty() }
    }

    /** Where our serve starts from, under their court while it waits for
     * its evaluation: 5 7 6 9 1 from the left, below the net; saved with
     * it, remembered for the server at their next serve; touched again,
     * taken back; not for their serve. */
    @Test
    fun theServeStartIsTouchedUnderTheCourt() {
        show()
        val start = { label: String -> hasContentDescription("${string(R.string.serve_start)} $label") and hasClickAction() }
        val chosen = { label: String -> start(label) and hasStateDescription(string(R.string.zone_chosen)) }
        val zone = { label: String -> hasContentDescription("${string(R.string.serve_zone)} $label") and hasClickAction() }
        rule.waitFor { rule.onAllNodes(start("1")).fetchSemanticsNodes().size == 1 }
        val at = { node: androidx.compose.ui.test.SemanticsMatcher -> rule.onNode(node).fetchSemanticsNode().positionInRoot }
        val xs = listOf("5", "7", "6", "9", "1").map { at(start(it)).x }
        assertEquals(xs.sorted(), xs)
        // under the net: under the cells at the net of their court
        assertTrue(at(start("6")).y > at(zone("3B")).y)
        assertTrue(rule.onAllNodes(hasStateDescription(string(R.string.zone_chosen))).fetchSemanticsNodes().isEmpty())
        rule.onNode(start("1")).performClick()
        rule.waitFor { rule.onAllNodes(chosen("1")).fetchSemanticsNodes().size == 1 }
        touch("#")
        rule.waitFor { saved().events.size == 1 }
        assertEquals("1", saved().events[0].serveStart)
        // the same server: from 1 again, taken back
        rule.waitFor { rule.onAllNodes(chosen("1")).fetchSemanticsNodes().size == 1 }
        rule.onNode(start("1")).performClick()
        rule.waitFor { rule.onAllNodes(chosen("1")).fetchSemanticsNodes().isEmpty() }
        touch("=")
        rule.waitFor { saved().events.size == 2 }
        assertEquals(listOf(null, "1"), saved().events.map { it.serveStart })
        // their serve: no zones to start from
        rule.waitFor { rule.onAllNodes(start("1")).fetchSemanticsNodes().isEmpty() }
    }

    /** Their serve: once the receiver is touched, our court with its
     * cells while the reception waits for its evaluation, the net at the
     * top; where we received saved with it. */
    @Test
    fun theReceptionZoneIsTouchedOnOurCourt() {
        show()
        val zone = { label: String -> hasContentDescription("${string(R.string.reception_zone)} $label") and hasClickAction() }
        touch("=")
        rule.waitFor { saved().events.size == 1 }
        assertTrue(rule.onAllNodes(zone("6A")).fetchSemanticsNodes().isEmpty())
        touch("18")
        rule.waitFor { rule.onAllNodes(zone("6A")).fetchSemanticsNodes().size == 1 }
        // ours: 4 at the net on the left, 1 at our end line on the right
        val top = { label: String -> rule.onNode(zone(label)).fetchSemanticsNode().positionInRoot }
        assertTrue(top("4C").y < top("1A").y && top("4C").x < top("1A").x)
        rule.onNode(zone("1D")).performClick()
        rule.onNode(zone("6A")).performClick()
        rule.waitForText("1D-6A (6/1)", substring = true)
        touch("+")
        rule.waitFor { saved().events.size == 2 }
        assertEquals("1D-6A (6/1)", saved().events[0].target)
    }

    @Test
    fun aServeErrorIsTheirPoint() {
        show()
        touch("=")
        rule.waitFor { score(saved()) == 0 to 1 }
    }

    /** The inverted P1, up in the bar in P1 in side out only, where it
     * makes a difference, goes with the events saved from then on: the set
     * resumed keeps it. */
    @Test
    fun theInvertedP1IsSavedWithTheEvents() {
        show()
        val chip = hasContentDescription(string(R.string.inverted_p1_description)) and hasClickAction()
        val chips = { rule.onAllNodes(chip).fetchSemanticsNodes().size }
        // we serve in P1: not there
        assertEquals(0, chips())
        // our serve error: they serve, P1 in side out
        touch("=")
        rule.waitFor { chips() == 1 }
        rule.onNode(chip).assertIsNotSelected().performClick()
        rule.waitFor { rule.onAllNodes(chip and isSelected()).fetchSemanticsNodes().size == 1 }
        touch(string(R.string.their_error))
        rule.waitFor { score(saved()) == 1 to 1 }
        assertTrue(saved().invertedP1)
        // we rotate and serve: gone again
        rule.waitFor { chips() == 0 }
    }

    /** The points without a cause, as the end of the rally of DataVolley:
     * "+1" (the team for TalkBack), on its side of the score; each a point, undone as
     * any event. */
    @Test
    fun thePointsWithoutACauseAreByTheScore() {
        show()
        // not while we serve: on the evaluation of the serve
        assertEquals(0, rule.onAllNodesWithText("+1").fetchSemanticsNodes().size)
        touch("+")
        rule.waitForTheRally()
        val x = { text: String -> rule.onNode(hasContentDescription(text) and hasClickAction()).fetchSemanticsNode().boundsInRoot.left }
        val home = saved().home
        assertEquals(home, x("+1 Italia") < x("+1 Cortona"))
        touch("+1 Cortona")
        rule.waitFor { score(saved()) == 0 to 1 }
        assertEquals(EventTypeEnum.PL, saved().events.first().event)
        undo()
        rule.waitFor { score(saved()) == 0 to 0 }
        touch("+1 Italia")
        rule.waitFor { score(saved()) == 1 to 0 }
        // the next rally, our serve again: there after it, never with the
        // player chosen
        touch("+")
        rule.waitForTheRally()
        touch("Paola Egonu")
        rule.waitForText("18 · Paola Egonu")
        assertEquals(0, rule.onAllNodesWithText("+1").fetchSemanticsNodes().size)
    }

    /** The reception, up in the bar, only before their serve: 3, 4, 2,
     * written on their ace, then 3 again. */
    @Test
    fun theReceptionIsToldBeforeTheirServe() {
        show()
        val chip = { n: Int -> hasContentDescription(string(R.string.reception_description, n)) }
        rule.onNode(chip(3)).assertIsNotEnabled()
        // our serve error: they serve
        touch("=")
        rule.waitFor { rule.onAllNodes(chip(3) and isEnabled()).fetchSemanticsNodes().size == 1 }
        rule.onNode(chip(3)).performClick()
        rule.waitFor { saved().events.size == 1 && rule.onAllNodes(chip(4)).fetchSemanticsNodes().size == 1 }
        rule.onNode(chip(4)).assertIsSelected()
    }

    @Test
    fun undoTakesBackTheLastEvent() {
        show()
        touch("#")
        rule.waitFor { score(saved()) == 1 to 0 }
        undo()
        rule.waitFor { score(saved()) == 0 to 0 }
        rule.waitFor { saved().events.isEmpty() }
    }

    @Test
    fun aRallyThroughThePlayers() {
        show()
        touch("+")
        touch("18")
        touch("defense")
        touch("+")
        // the setter can only attack: straight to the evaluation
        touch("8")
        touch("#")
        rule.waitFor { score(saved()) == 1 to 0 }
        // the last first: the attack of the setter, on the second touch
        val events = saved().events.map { listOf(it.name, it.symbol, it.player?.name) }
        assertEquals(listOf("attack", "#", "Alessia Orro"), events.first())
        assertEquals(3, events.size)
    }

    /** Our attack: where it went, touched on their court as our server
     * sees it (the net at the bottom, 1 at the top on the left). */
    @Test
    fun theAttackZoneIsTouchedOnTheirCourt() {
        show()
        val zone = { label: String -> hasContentDescription("${string(R.string.attack_zone)} $label") and hasClickAction() }
        touch("+")
        touch("18")
        touch("defense")
        touch("+")
        assertTrue(rule.onAllNodes(zone("5A")).fetchSemanticsNodes().isEmpty())
        // the setter can only attack: the evaluation and the court
        touch("8")
        rule.waitFor { rule.onAllNodes(zone("5A")).fetchSemanticsNodes().size == 1 }
        val at = { label: String -> rule.onNode(zone(label)).fetchSemanticsNode().positionInRoot }
        assertTrue(at("1A").y < at("4C").y && at("1A").x < at("4C").x)
        rule.onNode(zone("5A")).performClick()
        rule.waitForText("5A", substring = true)
        touch("#")
        rule.waitFor { score(saved()) == 1 to 0 }
        assertEquals("5A", saved().events[0].target)
    }

    /** Our dig: where we dug their attack, touched on our court (the net
     * at the top, 4 on the left). */
    @Test
    fun theDigZoneIsTouchedOnOurCourt() {
        show()
        val zone = { label: String -> hasContentDescription("${string(R.string.dig_zone)} $label") and hasClickAction() }
        touch("+")
        touch("18")
        touch("defense")
        rule.waitFor { rule.onAllNodes(zone("6B")).fetchSemanticsNodes().size == 1 }
        val at = { label: String -> rule.onNode(zone(label)).fetchSemanticsNode().positionInRoot }
        assertTrue(at("4C").y < at("1A").y && at("4C").x < at("1A").x)
        rule.onNode(zone("1C")).performClick()
        rule.onNode(zone("6B")).performClick()
        rule.waitForText("1C-6B (6/1)", substring = true)
        touch("+")
        rule.waitFor { saved().events.size == 2 }
        assertEquals("1C-6B (6/1)", saved().events[0].target)
    }

    /** Our block: where we blocked, only the zones at the net on our court
     * (4, 3, 2 from the left), whole: no cells. */
    @Test
    fun theBlockZoneIsTouchedAtTheNet() {
        show()
        val zone = { label: String -> hasContentDescription("${string(R.string.block_zone)} $label") and hasClickAction() }
        touch("+")
        // Paola Egonu, opposite, in the front row
        touch("18")
        touch("block")
        rule.waitFor { rule.onAllNodes(zone("3")).fetchSemanticsNodes().size == 1 }
        assertTrue(rule.onAllNodes(zone("3A")).fetchSemanticsNodes().isEmpty())
        assertTrue(rule.onAllNodes(zone("8")).fetchSemanticsNodes().isEmpty())
        val at = { label: String -> rule.onNode(zone(label)).fetchSemanticsNode().positionInRoot }
        assertTrue(at("4").x < at("3").x && at("3").x < at("2").x)
        rule.onNode(zone("2")).performClick()
        // and how many blocked: two, read whole
        rule.onNode(hasContentDescription("2 blockers") and hasClickAction()).performClick()
        touch("+")
        rule.waitFor { saved().events.size == 2 }
        assertEquals("2", saved().events[0].target)
        assertEquals("2 blockers", saved().events[0].blockers)
    }

    /** Our attack: where it starts from, up in the bar in place of the
     * reception (closed), "from 2" for the opposite in the front row in
     * break; the attack said in the pill on the court, no title; each touch
     * the next zone of the row, TalkBack reading it whole; saved with the
     * attack and given back by the undo. Not there for the other events. */
    @Test
    fun theZoneOurAttackStartsFrom() {
        show()
        val zone = { z: String -> hasContentDescription("${string(R.string.attack_start_zone)} $z") and hasClickAction() }
        val zones = { rule.onAllNodes(hasText("from ", substring = true) and hasClickAction()).fetchSemanticsNodes().size }
        val reception = { rule.onAllNodes(hasText(string(R.string.reception_n, 3))).fetchSemanticsNodes().size }
        // our serve: none, the reception there
        assertEquals(0, zones())
        assertEquals(1, reception())
        touch("+")
        // Paola Egonu, opposite, in the front row
        touch("18")
        touch("attack")
        rule.waitFor { rule.onAllNodes(zone("2")).fetchSemanticsNodes().size == 1 }
        rule.onNode(hasText("from 2") and hasClickAction()).assertExists()
        // in place of the reception, in the bar above the score
        assertEquals(0, reception())
        val score = rule.onNode(hasText("Cortona", substring = true)).fetchSemanticsNode().boundsInRoot
        assertTrue(rule.onNode(zone("2")).fetchSemanticsNode().boundsInRoot.bottom <= score.top)
        // the attack in the pill on the court, no title
        rule.onNode(hasText("ATTACK · 18 Paola Egonu", substring = true)).assertExists()
        assertTrue(rule.onAllNodes(hasText("attack · ", substring = true)).fetchSemanticsNodes().isEmpty())
        rule.onNode(zone("2")).performClick()
        rule.waitFor { rule.onAllNodes(zone("4")).fetchSemanticsNodes().size == 1 }
        rule.onNode(zone("4")).performClick()
        rule.waitFor { rule.onAllNodes(zone("3")).fetchSemanticsNodes().size == 1 }
        rule.onNode(zone("3")).performClick()
        rule.waitFor { rule.onAllNodes(zone("2")).fetchSemanticsNodes().size == 1 }
        rule.onNode(zone("2")).performClick()
        rule.waitFor { rule.onAllNodes(zone("4")).fetchSemanticsNodes().size == 1 }
        touch("+")
        rule.waitFor { saved().events.size == 2 }
        assertEquals(EventTypeEnum.A, saved().events[0].event)
        assertEquals(0, zones())
        // the undo gives it back
        undo()
        rule.waitFor { rule.onAllNodes(zone("4")).fetchSemanticsNodes().size == 1 }
    }

    /** The eleven sets of a middle blocker (023, decision 16): where they
     * don't all fit, the ones the team uses the most and "…" for the
     * others, read as such; one chosen from there goes in the row, in
     * place of the least used, and is saved with the attack; the next
     * attack, the row as it was. */
    @Test
    fun theSetsOfAMiddleBlockerNotInTheRow() {
        show()
        val inRow = { code: String -> rule.onAllNodes(hasContentDescription(code) and hasClickAction()).fetchSemanticsNodes().size }
        val others = hasContentDescription(string(R.string.other_sets)) and hasClickAction()
        val attack = { event: Boolean ->
            // Sarah Fahr, middle blocker, in the front row
            touch("17")
            // after our dig, the attack is the only event she can make
            if (event) touch("attack")
            rule.waitForText("hole")
        }
        touch("+")
        attack(true)
        // a new women's team: 1, 2, CC, 7, F, as many as fit
        assertEquals(1, inRow("1"))
        assertEquals(0, inRow("B"))
        rule.onNode(others).performClick()
        rule.onNode(hasText("B") and hasClickAction()).performClick()
        rule.waitFor { inRow("B") == 1 }
        touch("+")
        rule.waitFor { saved().events.size == 2 }
        assertEquals(EventTypeEnum.A, saved().events[0].event)
        assertEquals("B", saved().events[0].technique)
        // the dig of Ekaterina Antropova, behind, and the middle blocker
        // again: B not in the row in this set
        touch("9")
        touch("defense")
        touch("+")
        attack(false)
        assertEquals(0, inRow("B"))
        rule.onNode(others).assertExists()
    }

    /** From the changes of the lineup, the libero for a player touched on
     * court: saved with the player; in their place after a rally. */
    @Test
    fun theLiberoForAPlayerOfTheBackRow() {
        show()
        rule.onNode(hasContentDescription(string(R.string.lineup)) and hasClickAction()).performClick()
        touch(string(R.string.libero_for_short))
        // Ekaterina Antropova, outside hitter 2, in position 5
        touch("9")
        rule.waitFor { saved().events.size == 1 }
        val first = saved().events.first()
        assertEquals(EventTypeEnum.LF, first.event)
        assertEquals("Ekaterina Antropova", first.player?.name)
        // out of the middle blocker at once, in for her after our ace
        assertTrue(saved().court.none { it.libero })
        touch("#")
        rule.waitFor { score(saved()) == 1 to 0 }
        val court = saved().court
        assertTrue(court.any { it.libero })
        assertTrue(court.none { it.name == "Ekaterina Antropova" })
        assertTrue(court.any { it.name == "Anna Danesi" })
    }

    @Test
    fun theSetOverAsksToGoBackOrUndo() {
        show()
        repeat(25) { touch("#") }
        rule.waitForText(string(R.string.set_won, 1))
        rule.waitForText(string(R.string.score_to, 25, 0))
        // saved: no set in progress, the next one to start
        core { it.setStart(team, match) }
        // a mistake: the last point goes back, the set goes on
        rule.onNode(hasText(string(R.string.undo)) and hasClickAction()).performClick()
        rule.waitFor { score(saved()) == 24 to 0 }
        touch("#")
        rule.waitForText(string(R.string.set_won, 1))
        rule.onNode(hasText(string(R.string.ok)) and hasClickAction()).performClick()
        rule.waitFor { back == 1 }
    }

    /** The two sets before scouted with the core, the last one here but its
     * last point, touched with `last`: `point` scores each. */
    private fun lastSet(point: (Scouting) -> Unit, last: () -> Unit) {
        repeat(3) { set ->
            core { c -> c.scouting(team, match).use { s -> repeat(if (set < 2) 25 else 24) { point(s) } } }
            if (set < 2) startNextSet(team, match)
        }
        show()
        last()
    }

    private val ourAce = { s: Scouting -> s.chooseEval(EvalEnum.PERFECT) }
    // our serve wrong, then theirs a point
    private val theirPoint = { s: Scouting ->
        when (s.state().servingTeam) {
            TeamSideEnum.US -> s.chooseEval(EvalEnum.ERROR)
            TeamSideEnum.THEM -> s.chooseEvent(EventTypeEnum.OS)
        }
    }

    @Test
    fun theSetThatWinsTheMatchSaysSo() {
        lastSet({ val _ = ourAce(it) }) { touch("#") }
        rule.waitForText(string(R.string.match_won))
        rule.waitForText(string(R.string.sets_score, 3, 0))
        rule.waitForText(List(3) { string(R.string.score_to, 25, 0) }.joinToString(", "))
        rule.shot("match-won")
        rule.onNode(hasText(string(R.string.ok)) and hasClickAction()).performClick()
        rule.waitFor { back == 1 }
    }

    @Test
    fun theSetThatLosesTheMatchSaysSoAndCanBeUndone() {
        lastSet({ val _ = theirPoint(it) }) { touch(string(R.string.their_point)) }
        rule.waitForText(string(R.string.match_lost))
        rule.waitForText(string(R.string.sets_score, 0, 3))
        rule.shot("match-lost")
        // a mistake: the last point goes back, the match goes on
        rule.onNode(hasText(string(R.string.undo)) and hasClickAction()).performClick()
        rule.waitFor { score(saved()) == 0 to 24 }
    }
}

