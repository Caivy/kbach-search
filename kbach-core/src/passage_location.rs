//! Resolves the location labels stored in existing indexes for document navigation.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PassageLocation {
    #[default]
    Unspecified,
    Sheet {
        name: String,
        row: Option<usize>,
    },
    Page(usize),
    Slide(usize),
    Text(String),
}

impl PassageLocation {
    pub fn from_label(label: &str) -> Self {
        if matches!(label, "" | "filename" | "path") {
            return Self::Unspecified;
        }
        if let Some((name, row)) = sheet_row(label) {
            return Self::Sheet {
                name: name.into(),
                row: Some(row),
            };
        }
        if let Some(page) = label.strip_prefix("page ").and_then(first_number) {
            return Self::Page(page);
        }
        if let Some(slide) = label.strip_prefix("slide ").and_then(first_number) {
            return Self::Slide(slide);
        }
        Self::Text(label.into())
    }

    pub fn matches_unit(&self, label: &str) -> bool {
        match self {
            Self::Unspecified => false,
            Self::Sheet { name, row } => sheet_row(label)
                .is_some_and(|(sheet, unit_row)| sheet == name && Some(unit_row) == *row),
            Self::Page(page) => label.strip_prefix("page ").and_then(first_number) == Some(*page),
            Self::Slide(slide) => {
                label.strip_prefix("slide ").and_then(first_number) == Some(*slide)
            }
            Self::Text(location) => location == label,
        }
    }
}

fn sheet_row(label: &str) -> Option<(&str, usize)> {
    let (sheet, row) = label.strip_prefix("sheet '")?.rsplit_once("' row ")?;
    Some((sheet, first_number(row)?))
}

fn first_number(s: &str) -> Option<usize> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_location_accepts_delimiters_in_sheet_names_and_uses_the_first_row() {
        let location = PassageLocation::from_label("sheet 'Staff' row archive' row 7–12");
        assert_eq!(
            location,
            PassageLocation::Sheet {
                name: "Staff' row archive".into(),
                row: Some(7)
            }
        );
        assert!(location.matches_unit("sheet 'Staff' row archive' row 7"));
    }
}
