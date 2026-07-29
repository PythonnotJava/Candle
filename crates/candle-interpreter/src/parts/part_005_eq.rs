impl PartialEq for FileState {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.mode == other.mode
            && self.handle.is_none() == other.handle.is_none()
    }
}

