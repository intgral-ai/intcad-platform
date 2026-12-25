//! A design material can name the stock grade a shop buys it as (`grade`, such as `6061-T6`),
//! where that grade came from (`grade_source`: `library`, the reviewed grade library, or `user`,
//! typed in by a person or an agent), the grade library's grade it was made from (`library`) and
//! the only processes that grade is made by (`processes`, such as `SLS` for a laser-sintering
//! powder). A material without them saves none of these keys, and an older design has none: its
//! materials have no grade, and its masses are unchanged. The last release refuses a design with
//! this change (the newer format number).
