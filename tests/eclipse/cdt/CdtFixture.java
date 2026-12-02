package com.loomgit.eclipse.smoke;

import org.eclipse.cdt.core.CCorePlugin;
import org.eclipse.cdt.core.CProjectNature;
import org.eclipse.cdt.core.model.CoreModel;
import org.eclipse.cdt.core.model.ITranslationUnit;
import org.eclipse.cdt.core.settings.model.CSourceEntry;
import org.eclipse.cdt.core.settings.model.ICProjectDescription;
import org.eclipse.cdt.core.settings.model.ICSourceEntry;
import org.eclipse.cdt.core.settings.model.extension.impl.CDataFactory;
import org.eclipse.cdt.core.settings.model.extension.impl.CDefaultConfigurationData;
import org.eclipse.core.resources.IFile;
import org.eclipse.core.resources.IProject;

public final class CdtFixture {
    public static void configure(IProject project) throws Exception {
        CProjectNature.addCNature(project, null);
        CCorePlugin core = CCorePlugin.getDefault();
        ICProjectDescription description = core.createProjectDescription(project, false);
        CDefaultConfigurationData data = new CDefaultConfigurationData("loomgit.debug", "Debug",
                CDataFactory.getDefault());
        data.initEmptyData();
        data.setSourceEntries(new ICSourceEntry[]{new CSourceEntry(project.getFullPath(), null, 0)});
        description.createConfiguration("org.eclipse.cdt.core.defaultConfigDataProvider", data);
        core.setProjectDescription(project, description);
    }

    public static boolean isTranslationUnit(IFile file) {
        return CoreModel.getDefault().create(file) instanceof ITranslationUnit;
    }
}
