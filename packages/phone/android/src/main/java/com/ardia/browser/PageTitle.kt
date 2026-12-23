package com.ardia.browser

internal data class PageTitle(val text: String, val url: String?) {
    fun at(address: String?): String {
        val isSamePage = url != null && address != null && BrowserUrl.withoutFragment(url) == BrowserUrl.withoutFragment(address)
        return if (isSamePage) text else ""
    }

    fun shownIn(state: PageState): PageState = if (state.failure == null) state.copy(title = at(state.url)) else state
}
