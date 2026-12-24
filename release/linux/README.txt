DragonSlayer for Linux - fan, battery and keyboard control for the MSI GF63 Thin
================================================================================
An open-source replacement for MSI Dragon Center, as a native Linux app.
Project page: https://github.com/roskuttan/DragonSlayer

INSTALL
  sudo ./install.sh
  It copies the app to /opt/dragonslayer, adds it to the app menu and lets
  it reach the laptop's controller without a password prompt (a polkit rule
  for its small helper only). Open "DragonSlayer" from the app menu.

  Needs: a desktop with an X server or XWayland (GNOME, KDE, ...), polkit
  (pkexec), and for the tray icon an AppIndicator tray (Ubuntu's GNOME has
  one; on plain GNOME install the "AppIndicator and KStatusNotifierItem
  Support" extension). Runtime libraries: GTK 3 and libayatana-appindicator3
  (installed on Ubuntu by default).

SECURE BOOT (stays on)
  A locked-down kernel (Secure Boot on) only loads drivers signed with a
  key it trusts. install.sh builds DragonSlayer's tiny EC module with DKMS
  (it needs dkms and linux-headers; it installs them if missing) and signs
  it with this machine's key. Enrolling that key is a one-time step:
   1. install.sh asks you to pick a one-time password;
   2. reboot: a blue "MOK Manager" screen appears;
   3. choose Enroll MOK -> Continue -> Yes, type the password, Reboot.
  After that DragonSlayer can change fan, battery and keyboard settings.
  The module writes only those settings, with valid values, on verified
  firmware; everything else is refused.
  Until the key is enrolled the app opens READ-ONLY and says so at the
  bottom: temperatures, fan speed and battery health still work.

TRY WITHOUT INSTALLING
  ./dragonslayer --mock    (demo mode with made-up readings)
  sudo ./dragonslayer-cli status

UNINSTALL
  sudo /opt/dragonslayer/uninstall.sh
  The fan goes back to the laptop's own curve.

Tested on the MSI GF63 Thin 10UC. Should work on the GF63 Thin 10UD and
10SC; fan control is reported working on the GF63 8RD. On other laptops it
opens read-only and changes nothing.

Not affiliated with MSI. Use at your own risk. License: MIT (LICENSE.txt).
