use super::*;
impl Drop for ReleasingGuard<'_> {
    fn drop(&mut self) {
        self.instance.releasing.set(self.instance.releasing.get() - 1);
    }
}

