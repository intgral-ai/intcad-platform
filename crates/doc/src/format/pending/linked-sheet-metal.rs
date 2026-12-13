//! A linked body remembers that it is sheet metal in the design it comes from
//! (`links.<id>.inherited[slot].sheet_metal`): it arrives as a plain solid body without its
//! flat pattern, and a release package says so instead of leaving it out unseen. When the link is
//! broken its Import keeps the mark, with that design's file name (`unlinked[slot].sheet_metal`,
//! beside the declared mass). A link without such a body saves nothing. An older design's links
//! have no mark until Update Links reads their files again, and one whose link was broken before
//! has none; nothing else changes for them. The last release refuses a design with this change
//! (the newer format number).
