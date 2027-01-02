// My sidebar layout (SPEC §8.10): networks in my order, and each network's channels in my
// own sections on top of the shared groups. The core does the ordering (`sort`, `section`);
// this only cuts the list up for the home screen. Pure, so the JVM tests cover it.
package com.eff3.rainshadow.core

/** One run of channels under a section header; [name] null is the unnamed top section. */
data class SidebarSection(val name: String?, val channels: List<BufferDTO>)

/** Networks in my order. */
fun sortNetworks(nets: List<NetworkDTO>): List<NetworkDTO> = nets.sortedBy { it.sort }

/** A network's channels in my order (by name where two share a place). */
fun sortChannels(chans: List<BufferDTO>): List<BufferDTO> =
    chans.sortedWith(compareBy({ it.sort }, { it.title.lowercase() }))

/**
 * [chans] (already in order) cut into sections, the unnamed one first. The core keeps a
 * section's channels together; should an update arrive between two that moved, a section
 * still shows once, where it first appears.
 */
fun sidebarSections(chans: List<BufferDTO>): List<SidebarSection> {
    val runs = LinkedHashMap<String?, MutableList<BufferDTO>>()
    runs[null] = mutableListOf()
    for (c in chans) runs.getOrPut(c.section?.takeIf { it.isNotEmpty() }) { mutableListOf() } += c
    return runs.filterValues { it.isNotEmpty() }.map { (name, list) -> SidebarSection(name, list) }
}

/** The named sections of [chans], in order (for "Move to section"). */
fun sectionNames(chans: List<BufferDTO>): List<String> = sidebarSections(chans).mapNotNull { it.name }
