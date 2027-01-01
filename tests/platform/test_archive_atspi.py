"""Regression for a bounded accessibility traversal with many archive windows."""
import unittest
from archive_atspi import walk_ids, scoped_entries, live_frame, dropdown_state, pair_member, pair_row

def entry(key, parent, name, role):
    return [('owner', key), None, ('owner', parent), 0, 0, (), name, role]

class ArchiveAtSpiTests(unittest.TestCase):
    def setUp(self):
        # The target is a real-shaped nested extraction panel; all unrelated
        # widgets deliberately consume the historical global traversal budget.
        self.tree={'root':['previous','extract'], 'previous':[f'old-{i}' for i in range(500)],
                   'extract':['destination','split'], 'split':['scroll'], 'scroll':['options'],
                   'options':['frame'], 'frame':['body'], 'body':['row'], 'row':['combo'],
                   'combo':['toggle','alternatives'], 'toggle':['value'],
                   'alternatives':['unselected']}
        self.cache=[
            entry('extract','root','Extraction path and options',23),
            entry('retired','root','Extraction path and options',23), # stale cache-only toplevel
            entry('combo','row','Update files',11), entry('toggle','combo','Update files',62),
            entry('value','toggle','Extract and replace files',29),
            entry('unselected','alternatives','Fresh existing files only',29),
            entry('stale','toggle','Fresh existing files only',29)] # stale cache child

    def children(self,parent):
        return self.tree.get(parent,[])

    def test_scoped_live_controls_survive_historical_global_budget(self):
        global_nodes,clipped=walk_ids('root',self.children)
        self.assertTrue(clipped)
        self.assertNotIn('combo',global_nodes)
        frame=live_frame(self.children('root'),self.cache,'Extraction path and options')
        self.assertEqual(frame,'extract')
        ids,clipped=walk_ids(frame,self.children)
        self.assertFalse(clipped)
        scoped=scoped_entries(self.cache,ids)
        self.assertNotIn('retired',[node[0][1] for node in scoped])
        self.assertNotIn('stale',[node[0][1] for node in scoped])
        self.assertIsNotNone(dropdown_state(scoped,'Update files','Extract and replace files'))
        self.assertIsNone(dropdown_state(scoped,'Update files','Fresh existing files only'))
        self.cache[4][6]='Fresh existing files only'
        self.assertIsNotNone(dropdown_state(scoped,'Update files','Fresh existing files only'))

    def test_value_from_another_dropdown_does_not_satisfy_this_field(self):
        ids,_=walk_ids('extract',self.children)
        target=scoped_entries(self.cache,ids)+[
            entry('other-combo','row','Conflict mode',11),
            entry('other-toggle','other-combo','Conflict mode',62),
            entry('other-selected','other-toggle','Fresh existing files only',29)]
        self.assertIsNone(dropdown_state(target,'Update files','Fresh existing files only'))
        self.assertIsNotNone(dropdown_state(target,'Conflict mode','Fresh existing files only'))

    def test_scope_is_still_bounded_and_duplicate_live_frames_are_rejected(self):
        both=self.children('root')+['retired']
        with self.assertRaisesRegex(AssertionError,'ambiguous'):
            live_frame(both,self.cache,'Extraction path and options')
        ids,overflow=walk_ids('previous',self.children)
        self.assertEqual(500,len(ids))
        self.assertTrue(overflow)

    def test_drag_source_requires_label_in_live_archive_table_not_sidebar_or_dialog(self):
        table=entry('table','main','Archive contents',55)
        column=entry('row','table','Target details',90)
        real=entry('label','row','Target',29)
        other=entry('elsewhere','sidebar','Target',29)
        self.assertIsNone(pair_member([other,table,column], 'Target'))
        self.assertEqual(pair_member([other,table,column,real], 'Target'), real)
        self.assertIsNone(pair_member([other,column,real], 'Target'))
        self.assertIsNone(pair_member([other,table,entry('cycle','cycle','Target',29)], 'Target'))

    def test_native_folder_click_identifies_unique_table_row_for_selection_check(self):
        table=entry('table','main','Archive contents',55)
        row=entry('row','table','Target details',90)
        label=entry('label','row','Target',29)
        other=entry('tree-label','sidebar','Target',29)
        self.assertEqual(pair_row([other,table,row,label], 'Target'), row)
        self.assertIsNone(pair_row([other,table,row], 'Target'))
        dup=[entry('otherrow','table','Target details',90),
             entry('otherlabel','otherrow','Target',29)]
        self.assertIsNone(pair_row([table,row,label]+dup,'Target'))
        self.assertIsNone(pair_row([row,label],'Target'))

if __name__=='__main__':
    unittest.main()
