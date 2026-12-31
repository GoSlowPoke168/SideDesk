for f in /usr/share/images/desktop-base/{desktop-background,default} /usr/share/backgrounds/{,*/}default /usr/share/backgrounds/warty-final-ubuntu.png /usr/share/backgrounds/{,*/}*.{jpg,png} /usr/share/desktop-base/active-theme/grub/grub-16x9.png; do
    [ -f "$f" ] && case $(head -c 4 "$f" | od -An -tx1) in ' ff d8'* | ' 89 50 4e 47') exec cat "$f";; esac
done
