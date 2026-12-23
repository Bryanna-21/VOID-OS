# Merging 0.2.0 into 0.1.0

This archive holds only the new and changed files. From the folder that contains
`nebula-mobile/` (your unzipped 0.1.0):

    unzip -o nebula-mobile-0.2.0-overlay.zip

Using git, commit 0.1.0 first and unzip on a new branch so you can review the difference.

These 0.1.0 files are no longer used. They do no harm if left, and you can delete them:

- src/uaccess.rs
- src/arch/a64_user.S
- src/arch/a32_user.S
- logs/gicv3-refusal.log
