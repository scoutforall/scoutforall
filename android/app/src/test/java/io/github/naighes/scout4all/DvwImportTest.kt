package io.github.naighes.scout4all

import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import androidx.test.espresso.Espresso.pressBack
import io.github.naighes.scout4all.core.GenderEnum
import io.github.naighes.scout4all.core.MatchListing
import io.github.naighes.scout4all.core.TeamClassificationEnum
import io.github.naighes.scout4all.core.TeamForm
import io.github.naighes.scout4all.core.TeamListing
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A DataVolley file shared with the app (WhatsApp, Quick Share): imported
 * a step at a time, as the TUI. */
@RunWith(RobolectricTestRunner::class)
class DvwImportTest {
    @get:Rule val rule = createEmptyComposeRule()

    /** Three sets won by "Home" (players 1 to 7, the libero 7) against
     * "Visiting", on 2015-01-25: the fixture of the TUI. */
    private val threeSets: String =
        javaClass.classLoader!!.getResourceAsStream("three_sets.dvw")!!.use { it.readBytes() }.decodeToString()

    /** The activity, sent the file with this text, past the terms; the
     * country of the new teams the one of the settings, when given. */
    private fun share(text: String = threeSets, country: String? = "AT"): ActivityScenario<MainActivity> {
        core { it.acceptTerms() }
        country?.let { c -> core { it.setDefaultCountry(c) } }
        val file = File(app.cacheDir, "match.dvw").apply { writeText(text) }
        val intent = Intent(Intent.ACTION_SEND)
            .setType("application/octet-stream")
            .putExtra(Intent.EXTRA_STREAM, Uri.fromFile(file))
            .setClass(app, MainActivity::class.java)
        return ActivityScenario.launch(intent)
    }

    private fun tap(text: String) =
        rule.onNode(hasText(text) and hasClickAction()).performClick()

    /** A field of the new team, in the part of the screen that scrolls. */
    private fun choose(text: String) =
        rule.onNode(hasText(text) and hasClickAction()).performScrollTo().performClick()

    private fun gender(gender: GenderEnum) = choose(core { it.genders() }.first { it.value == gender }.name)

    private fun classification(classification: TeamClassificationEnum) =
        choose(core { it.classifications() }.first { it.value == classification }.name)

    /** The new team filled in, as the form of a team wants it. */
    private fun fillNewTeam() {
        gender(GenderEnum.WOMEN)
        classification(TeamClassificationEnum.REGIONAL)
    }

    private fun next() = tap(string(R.string.dvw_next))

    private fun teams() = core { it.teams() }.filterIsInstance<TeamListing.Team>()

    /** The home team, new: then its page, with the match won. */
    @Test
    fun aNewTeamImported() {
        share().use {
            rule.waitForText(string(R.string.import_dvw))
            rule.waitForText("Home - Visiting")
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            // the rules of 2015: six
            rule.waitForText("6")
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            // team B: no team like it, only its name to start
            rule.waitForText(string(R.string.dvw_opponent_question, "Visiting"))
            next()
            rule.waitForText(string(R.string.dvw_ready, "Home", 3, 7))
            rule.waitForText(string(R.string.dvw_against_name, "Visiting"))
            rule.waitForText(string(R.string.dvw_competition, "Test"))
            tap(string(R.string.save))
            rule.waitForText(string(R.string.dvw_imported, "Home"))
            val team = teams().single()
            val matches = core { it.matches(team.id) }
            assertTrue(matches.single().let { it is MatchListing.Match && it.won.toInt() == 3 && it.opponent == "Visiting" })
            val form = core { it.team(team.id) }.form
            assertEquals(
                Triple(TeamClassificationEnum.REGIONAL, GenderEnum.WOMEN, "AT"),
                Triple(form.classification, form.gender, form.country),
            )
            tap(string(R.string.dvw_imported, "Home"))
            rule.waitForText("Name1 Surname1")
        }
    }

    /** Home or visiting, no "both"; the activity made again on the way
     * keeps where the import is. The home team against team B made with
     * the players of the file, back on team B going back to team A: one
     * match. Then the visiting team into team B: the same match, refused
     * as soon as the team is chosen. */
    @Test
    fun theOtherSideIsTheSameMatchAcrossTheActivityMadeAgain() {
        share().use { scenario ->
            rule.waitForText(string(R.string.dvw_which_team))
            rule.onAllNodesWithText(string(R.string.dvw_visiting, "Visiting")).assertCountEquals(1)
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            scenario.recreate()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            rule.waitForText(string(R.string.dvw_opponent_question, "Visiting"))
            pressBack()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            choose(string(R.string.dvw_opponent_new, "Visiting"))
            next()
            rule.waitForText(string(R.string.dvw_against_team, "Visiting", 7))
            tap(string(R.string.save))
            rule.waitForText(string(R.string.dvw_imported, "Home"))
        }
        share().use {
            rule.waitForText(string(R.string.dvw_which_team))
            tap(string(R.string.dvw_visiting, "Visiting"))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_similar_found, "Visiting"))
            next()
            rule.waitForText(
                "Home – Visiting is saved already, played the same day with the same sets",
                substring = true,
            )
            assertEquals(listOf("Home", "Visiting"), teams().map { it.name }.sorted())
            val home = teams().first { it.name == "Home" }
            assertEquals(1, core { it.matches(home.id) }.size)
        }
    }

    /** Team B a new team from another country than A: asked only for a new
     * team, the one of A to start with. */
    @Test
    fun aNewTeamBFromAbroadHasItsCountry() {
        val label = string(R.string.opponent_country)
        val slovenia = hasText("Slovenia") and hasClickAction() and !hasSetTextAction()
        share().use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            rule.waitForText(string(R.string.dvw_opponent_question, "Visiting"))
            rule.onAllNodesWithContentDescription("$label, Austria").assertCountEquals(0)
            choose(string(R.string.dvw_opponent_new, "Visiting"))
            rule.onNodeWithContentDescription("$label, Austria").performScrollTo().performClick()
            rule.onNodeWithText(string(R.string.search_country)).performTextInput("Slovenia")
            rule.waitUntil(5_000) { rule.onAllNodes(slovenia).fetchSemanticsNodes().size == 1 }
            rule.onNode(slovenia).performClick()
            rule.onNodeWithContentDescription("$label, Slovenia").assertExists()
            next()
            rule.waitForText(string(R.string.dvw_against_team, "Visiting", 7))
            tap(string(R.string.save))
            rule.waitForText(string(R.string.dvw_imported, "Home"))
            assertEquals(
                mapOf("Home" to "AT", "Visiting" to "SI"),
                teams().associate { t -> t.name to core { it.team(t.id) }.form.country },
            )
        }
    }

    /** Team B a team whose side doesn't translate: the check says the
     * match goes in only from the side of team A, and why. */
    @Test
    fun aMatchOnOneSideSaysWhy() {
        share(threeSets.replaceFirst("a11SM-", "a12SM-")).use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            choose(string(R.string.dvw_opponent_new, "Visiting"))
            next()
            rule.waitForText(string(R.string.dvw_against_team, "Visiting", 7))
            rule.waitForText(
                "Only the side of Home, without the touches of Visiting: set 1, line 34",
                substring = true,
            )
            rule.onNodeWithTag(BANNER_TAG, useUnmergedTree = true).assertExists()
        }
    }

    /** Imported again: the team like it proposed, the match refused, to
     * delete first. */
    @Test
    fun aMatchSavedAlready() {
        share().use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            rule.waitForText(string(R.string.dvw_opponent_question, "Visiting"))
            next()
            tap(string(R.string.save))
            rule.waitForText(string(R.string.dvw_imported, "Home"))
        }
        share().use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_similar_found, "Home"))
            rule.waitForText(string(R.string.dvw_same_name), substring = true)
            next()
            rule.waitForText(
                "Home – Visiting is saved already, played the same day with the same sets: " +
                    "to import it again, delete it first",
            )
            rule.waitForText(string(R.string.dvw_failed))
            rule.waitForText(string(R.string.dvw_nothing_saved, "Home"))
            assertEquals(1, teams().size)
        }
    }

    private fun save(gender: GenderEnum, level: TeamClassificationEnum) =
        core { it.saveTeam(null, TeamForm("Home", level, gender, "IT", "2014")) }

    /** Two levels of a club with one name: each says its gender and level,
     * none chosen until the user does. */
    @Test
    fun twoTeamsWithTheNameAreLeftToTheUser() {
        save(GenderEnum.WOMEN, TeamClassificationEnum.TOP_INTERNATIONAL)
        save(GenderEnum.WOMEN, TeamClassificationEnum.REGIONAL)
        share(threeSets.replaceFirst(";Test;", ";Serie B1 Femminile;")).use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_choose_team))
            rule.onNodeWithText(string(R.string.dvw_next)).assertIsNotEnabled()
            choose("Home 2014 · women · regional (same name)")
            rule.onAllNodesWithText(string(R.string.dvw_choose_team)).assertCountEquals(0)
            rule.onNodeWithText(string(R.string.dvw_next)).assertIsEnabled()
            next()
            rule.waitForText(string(R.string.dvw_opponent_question, "Visiting"))
        }
    }

    /** Only the men of the club, a file of women: a new team proposed, its
     * gender the one of the file. */
    @Test
    fun aTeamOfTheOtherGenderIsNotProposed() {
        save(GenderEnum.MEN, TeamClassificationEnum.REGIONAL)
        share(threeSets.replaceFirst(";Test;", ";Serie B1 Femminile;")).use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText("Home 2014 · men · regional (same name)")
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            classification(TeamClassificationEnum.REGIONAL)
            next()
            rule.waitForText(string(R.string.dvw_opponent_question, "Visiting"))
            next()
            tap(string(R.string.save))
            rule.waitForText(string(R.string.dvw_imported, "Home"))
            assertEquals(
                listOf(GenderEnum.MEN, GenderEnum.WOMEN),
                teams().map { t -> core { it.team(t.id) }.form.gender }.sortedBy { it?.name },
            )
        }
    }

    /** The new team needs its level, gender and country, as the form of a
     * team: what's missing said next to its field, the import still on
     * the team; nothing saved until it's all there. */
    @Test
    fun aNewTeamNeedsLevelGenderAndCountry() {
        share(country = null).use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            next()
            rule.waitForText("Classification is required")
            classification(TeamClassificationEnum.REGIONAL)
            rule.onAllNodesWithText("Classification is required").assertCountEquals(0)
            next()
            rule.waitForText("Gender is required")
            gender(GenderEnum.WOMEN)
            next()
            rule.waitForText("Country is required")
            rule.onNodeWithText(string(R.string.dvw_new_team_of, "Home", "2014")).assertExists()
            assertTrue(teams().isEmpty())
        }
    }

    /** Sets that don't add up: not imported, the reason said. */
    @Test
    fun aMatchNotTranslatedSaysWhy() {
        share(threeSets.replaceFirst("True;;;;25-0;;", "True;;;;25-3;;")).use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            next()
            rule.waitForText(string(R.string.dvw_new_team_of, "Home", "2014"))
            fillNewTeam()
            next()
            rule.waitForText("25-3 in the file, 25-0 from its rallies", substring = true)
            assertTrue(teams().isEmpty())
        }
    }

    /** Back goes back a step, and from the first one to the teams. */
    @Test
    fun backGoesBackAStep() {
        share().use {
            rule.waitForText(string(R.string.dvw_which_team))
            next()
            rule.waitForText(string(R.string.dvw_substitutions))
            rule.onNode(hasText(string(R.string.dvw_substitutions))).assertExists()
            pressBack()
            rule.waitForText(string(R.string.dvw_which_team))
            pressBack()
            rule.waitForText(string(R.string.app_name))
        }
    }
}
