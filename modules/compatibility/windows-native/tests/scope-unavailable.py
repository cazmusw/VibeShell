"""Run only against a binary compiled without MOSAIC_WINDOWS_SYSTEMCTL."""
from maintenance import NativeMaintenance
case=NativeMaintenance('test_retire_and_restore')
try:
    case.setUp()
    p=case.call('--retire-preview',case.app)
    case.call('--retire-id',case.app,'--confirm','--approved-plan',p['approval'],ok=False)
    assert case.saved.read_bytes()==b'keep actual save'
    assert case.db.row(case.app)['status']=='installed'
    assert not list((case.db.root/'backups').iterdir())
finally:
    case.doCleanups()
print('Unconfigured compile-time scope provider denied; original prefix and DB unchanged.')
