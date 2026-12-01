import Foundation
import IOBluetooth
import IOKit

/// Brings a Bluetooth headset back to this Mac, as Connect in the Bluetooth menu does: AirPods
/// the iPhone took in the middle of a recording (`scrawl-helper bluetooth-connect ADDRESS`).
enum Bluetooth {
  static func connect(address: String) -> [String: Any] {
    guard let device = IOBluetoothDevice(addressString: address) else {
      return ["connected": false, "message": "No Bluetooth device \(address)"]
    }
    if device.isConnected() {
      return ["connected": true, "already": true]
    }
    let status = device.openConnection()
    if status == kIOReturnSuccess {
      return ["connected": true]
    }
    return ["connected": false, "message": "openConnection returned \(String(format: "0x%08x", status))"]
  }
}
