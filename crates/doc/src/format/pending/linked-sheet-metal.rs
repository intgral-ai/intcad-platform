//! A linked body remembers that it is sheet metal in the design it comes from
//! (`links.<id>.inherited[slot].sheet_metal`): it arrives as a plain solid body without its
//! flat pattern, and a release package says so instead of leaving it out unseen. A link without such a body saves nothing. An older design's links have no mark until
//! Update Links reads their files again; nothing else changes for them. The last release refuses
//! a design with this change (the newer format number).
