package com.eff3.rainshadow.core

import org.junit.Assert.assertEquals
import org.junit.Test

class LayoutTest {
    private fun chan(title: String, sort: Int, section: String? = null, group: String? = null) =
        BufferDTO(BufferRef("channel", network = "n", id = title), "#$title", section = section, sort = sort, group = group)

    private fun net(id: String, sort: Int) = NetworkDTO(id, id, "https://orca.example", "m", "tahlequah", "fp", sort = sort)

    @Test fun networksBySort() {
        val nets = listOf(net("lpod", 2), net("jpod", 0), net("kpod", 1))
        assertEquals(listOf("jpod", "kpod", "lpod"), sortNetworks(nets).map { it.id })
    }

    @Test fun channelsBySortNotGroupOrName() {
        // My order wins over the shared group and the name.
        val chans = listOf(chan("salmon", 2, group = "a"), chan("tides", 0, group = "z"), chan("calls", 1))
        assertEquals(listOf("#tides", "#calls", "#salmon"), sortChannels(chans).map { it.title })
    }

    @Test fun tiesFallBackToName() {
        val chans = listOf(chan("Tides", 0), chan("calls", 0))
        assertEquals(listOf("#calls", "#Tides"), sortChannels(chans).map { it.title })
    }

    @Test fun sectionsInOrderUnnamedFirst() {
        val chans = sortChannels(listOf(
            chan("sightings", 3, "jpod"), chan("general", 0), chan("calls", 1, "lpod"), chan("tides", 2, "lpod"), chan("hydrophones", 4, "jpod"),
        ))
        val s = sidebarSections(chans)
        assertEquals(listOf(null, "lpod", "jpod"), s.map { it.name })
        assertEquals(listOf("#calls", "#tides"), s[1].channels.map { it.title })
        assertEquals(listOf("lpod", "jpod"), sectionNames(chans))
    }

    @Test fun emptyNameIsTheUnnamedSection() {
        val s = sidebarSections(listOf(chan("calls", 0, "jpod"), chan("general", 1, "")))
        // Unnamed first even when the list has it later; no empty sections.
        assertEquals(listOf(null, "jpod"), s.map { it.name })
        assertEquals(listOf(SidebarSection("jpod", listOf(chan("calls", 0, "jpod")))), sidebarSections(listOf(chan("calls", 0, "jpod"))))
    }

    @Test fun aSplitSectionShowsOnce() {
        // Between two updates of a move, a section can be split for a moment.
        val s = sidebarSections(listOf(chan("a", 0, "jpod"), chan("b", 1, "lpod"), chan("c", 2, "jpod")))
        assertEquals(listOf("jpod", "lpod"), s.map { it.name })
        assertEquals(listOf("#a", "#c"), s[0].channels.map { it.title })
    }
}
