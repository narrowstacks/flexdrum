//! The viewer's surround: the neutral gray around the picture, chosen apart from the UI theme so
//! a light interface does not change how bright a picture looks.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ViewerSurround {
    Black,
    #[default]
    DarkGray,
    /// Middle gray, as a print viewing booth.
    Gray18,
}

impl ViewerSurround {
    pub const ALL: [ViewerSurround; 3] = [
        ViewerSurround::Black,
        ViewerSurround::DarkGray,
        ViewerSurround::Gray18,
    ];

    /// The surround's name as shown.
    pub fn label(self) -> String {
        match self {
            ViewerSurround::Black => crate::t!("appearance-surround-black"),
            ViewerSurround::DarkGray => crate::t!("appearance-surround-dark-gray"),
            ViewerSurround::Gray18 => crate::t!("appearance-surround-gray18"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ViewerSurround::Black => "black",
            ViewerSurround::DarkGray => "dark",
            ViewerSurround::Gray18 => "gray18",
        }
    }

    /// Always R = G = B, so the surround never tints the picture.
    pub fn rgb(self) -> u32 {
        match self {
            ViewerSurround::Black => 0x000000,
            ViewerSurround::DarkGray => 0x141414,
            ViewerSurround::Gray18 => 0x767676,
        }
    }
}
