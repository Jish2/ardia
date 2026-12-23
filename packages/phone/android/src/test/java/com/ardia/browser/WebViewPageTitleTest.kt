package com.ardia.browser

import android.content.Context
import android.webkit.WebView
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WebViewPageTitleTest {
    private class TitledWebView(context: Context) : WebView(context) {
        var shownUrl: String? = null
        var shownTitle: String? = null

        override fun getUrl(): String? = shownUrl

        override fun getTitle(): String? = shownTitle
    }

    @Test
    fun aTitleIsShownOnlyWithTheAddressItBelongsTo() {
        val context: Context = RuntimeEnvironment.getApplication()
        val article = "https://e.example/article"
        val untitled = "https://e.example/untitled"
        val down = "https://down.example/"
        val page = WebViewPage("tab-1", false, DevelopmentWebViewEngine(context), PageSetup.fresh(article, VisitKind.Typed), null)
        val web = TitledWebView(context)
        WebViewPage::class.java.getDeclaredField("webView").apply { isAccessible = true }.set(page, web)
        val seen = mutableListOf<Pair<String, String>>()
        fun step(name: String, run: () -> Unit) {
            run()
            seen += name to page.state.value.title
        }
        fun commit(url: String, title: String, isReload: Boolean = false) {
            web.shownUrl = url
            web.shownTitle = title
            page.historyUpdated(web, url, isReload)
        }
        try {
            page.pageStarted(web, article)
            commit(article, "")
            step("title arrives") { page.titleReceived(web, "Article") }
            step("reload starts") { page.pageStarted(web, article) }
            step("fragment changes") { commit("$article#notes", "Article") }
            step("page moves itself to another address") { commit("$article/2", "Article") }
            step("next page starts") { page.pageStarted(web, untitled) }
            step("next page is stopped") { page.stop() }
            assertEquals("$article/2", page.state.value.url)
            step("title changes while the next page is loading") {
                web.shownUrl = untitled
                page.titleReceived(web, "Article (1)")
            }
            step("that load is stopped") { page.stop() }
            page.pageStarted(web, untitled)
            step("untitled page finishes") {
                commit(untitled, untitled)
                page.titleReceived(web, untitled)
                page.pageFinished(web, untitled)
            }
            step("back to a page that was reloaded earlier") {
                page.pageStarted(web, article)
                commit(article, "Article", isReload = true)
            }
            step("load fails") { page.failed(web, down, NetworkFailure.HostNotFound) }
            step("error page shows") {
                page.pageStarted(web, down)
                commit(down, "Webpage not available")
            }
            step("untitled page loads when tried again") {
                page.startRendererNavigation(web, down, isRedirect = false, hasGesture = false)
                page.pageStarted(web, down)
                commit(down, "Webpage not available", isReload = true)
                page.titleReceived(web, down)
            }
        } finally {
            page.discard()
        }
        val expected = listOf(
            "title arrives" to "Article",
            "reload starts" to "Article",
            "fragment changes" to "Article",
            "page moves itself to another address" to "Article",
            "next page starts" to "",
            "next page is stopped" to "Article",
            "title changes while the next page is loading" to "Article (1)",
            "that load is stopped" to "Article (1)",
            "untitled page finishes" to "",
            "back to a page that was reloaded earlier" to "Article",
            "load fails" to "down.example",
            "error page shows" to "down.example",
            "untitled page loads when tried again" to "",
        )
        assertEquals(expected.joinToString("\n"), seen.joinToString("\n"))
    }
}
