// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
import 'dart:io';

import 'package:device_info_plus/device_info_plus.dart';

Future<String?>? _name;

/// The phone's name, as the player says it of a change made from it ("from
/// Moose's Pixel"): read once, then kept.
///
/// On Android it is the name in the phone's settings (`DEVICE_NAME`), or
/// its model when that is unset. iOS 16 and later give an app the model's
/// generic name ("iPhone") unless Apple grants it the user-assigned-name
/// entitlement, which this app does not have. Null where neither is known,
/// and on any other platform.
Future<String?> deviceName() => _name ??= _read();

Future<String?> _read() async {
  try {
    final info = DeviceInfoPlugin();
    if (Platform.isAndroid) {
      final android = await info.androidInfo;
      return android.name.trim().isNotEmpty ? android.name : android.model;
    }
    if (Platform.isIOS) {
      return (await info.iosInfo).name;
    }
  } on Object {
    // A plugin that cannot answer names nobody: the player still records
    // the change as from a phone.
  }
  return null;
}
